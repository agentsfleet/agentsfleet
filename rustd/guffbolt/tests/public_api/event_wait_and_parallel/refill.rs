//! A batch of read-only calls starts a waiting call as soon as any running
//! one ends, keeps its outputs in the order the model asked, and answers a
//! stop with the outputs before its first unfinished call.

mod board;

use std::sync::atomic::Ordering;

use guffbolt::{Call, CallOutcome, Ending, MAX_PARALLEL_READ_CALLS};

use self::board::{Board, Gated, answer_of, held, played, read, tag_of, write};

/// `count` reads tagged `r01`, `r02` and on, each with its tag as its id.
fn reads(count: usize) -> Vec<Call> {
    (1..=count)
        .map(|number| format!("r{number:02}"))
        .map(|tag| read(&tag, &tag))
        .collect()
}

#[tokio::test]
async fn a_slow_first_read_holds_one_place_while_every_other_read_runs() {
    let board = Board::holding(&["r01"]);
    let calls = reads(24);
    let mut conversation = Gated::asking(calls.clone(), &board);

    let ending = played(&mut conversation, async {
        // The other 23 reads end while the first still holds its place: the
        // ninth and every one after it started behind a read that never ended.
        board.wrote_all(&["end r09", "end r24"]).await;
        assert_eq!(board.at("end r01"), None, "the first read is still held");
        board.gate.add_permits(1);
    })
    .await;

    assert!(matches!(ending, Ending::Answered(ref said) if said == "done"));
    assert_eq!(
        board.peak.load(Ordering::SeqCst),
        MAX_PARALLEL_READ_CALLS,
        "every place is used, and none beyond them"
    );
    let asked: Vec<(String, String)> = calls
        .iter()
        .map(|call| (call.id.clone(), answer_of(tag_of(call))))
        .collect();
    assert_eq!(
        conversation.results(),
        asked,
        "each read's own bytes, in order"
    );
    let mut ended = held(&board.ended).clone();
    ended.sort_by_key(|(_tag, place, _outcome)| *place);
    let heard: Vec<(String, u64, CallOutcome)> = (0..24_u64)
        .map(|place| (format!("r{:02}", place + 1), place, CallOutcome::Succeeded))
        .collect();
    assert_eq!(ended, heard, "each read ends once, at its own place");
}

/// Stops a batch of six reads while the read tagged `held_tag` is held and
/// the other five have ended; answers what the transcript kept and how the
/// observer heard each call end.
async fn stopped_while(
    held_tag: &'static str,
) -> (Vec<(String, String)>, Vec<(String, CallOutcome)>) {
    let board = Board::holding(&[held_tag]);
    let mut conversation = Gated::asking(reads(6), &board);
    let stop = conversation.stop.clone();

    let ending = played(&mut conversation, async {
        let others: Vec<String> = (1..=6)
            .map(|number| format!("end r{number:02}"))
            .filter(|line| !line.ends_with(held_tag))
            .collect();
        let others: Vec<&str> = others.iter().map(String::as_str).collect();
        board.wrote_all(&others).await;
        stop.cancel();
    })
    .await;

    assert!(matches!(ending, Ending::Stopped));
    assert_eq!(held(&board.started).len(), 6, "each read started once");
    let mut ended: Vec<(String, CallOutcome)> = held(&board.ended)
        .iter()
        .map(|(tag, _place, outcome)| (tag.clone(), *outcome))
        .collect();
    ended.sort_by(|a, b| a.0.cmp(&b.0));
    (conversation.results(), ended)
}

/// What the observer hears of six reads when the one tagged `held_tag` is
/// cut by a stop and the rest answered.
fn all_but(held_tag: &str) -> Vec<(String, CallOutcome)> {
    (1..=6)
        .map(|number| format!("r{number:02}"))
        .map(|tag| {
            let outcome = if tag == held_tag {
                CallOutcome::Interrupted
            } else {
                CallOutcome::Succeeded
            };
            (tag, outcome)
        })
        .collect()
}

#[tokio::test]
async fn a_stop_with_the_first_read_unfinished_keeps_no_output() {
    let (kept, ended) = stopped_while("r01").await;

    assert_eq!(
        kept,
        Vec::new(),
        "five reads ended behind a read that did not"
    );
    assert_eq!(ended, all_but("r01"), "each read ends once");
}

#[tokio::test]
async fn a_stop_keeps_the_outputs_before_the_first_unfinished_read_and_none_past_it() {
    let (kept, ended) = stopped_while("r03").await;

    let before: Vec<(String, String)> = ["r01", "r02"]
        .map(|tag| (tag.to_owned(), answer_of(tag)))
        .to_vec();
    assert_eq!(
        kept, before,
        "the reads past the gap are not moved up into it"
    );
    assert_eq!(ended, all_but("r03"), "each read ends once");
}

#[tokio::test]
async fn reads_sharing_one_call_id_keep_their_own_outputs_in_order() {
    let board = Board::holding(&["a"]);
    let calls = ["a", "b", "c"].map(|tag| read("same", tag)).to_vec();
    let mut conversation = Gated::asking(calls, &board);

    let ending = played(&mut conversation, async {
        board.wrote_all(&["end b", "end c"]).await;
        board.gate.add_permits(1);
    })
    .await;

    assert!(matches!(ending, Ending::Answered(ref said) if said == "done"));
    let asked: Vec<(String, String)> = ["a", "b", "c"]
        .map(|tag| ("same".to_owned(), answer_of(tag)))
        .to_vec();
    assert_eq!(conversation.results(), asked);
}

#[tokio::test]
async fn a_write_waits_for_the_reads_before_it_and_holds_the_reads_after_it() {
    let board = Board::holding(&["r01"]);
    let mut calls = reads(3);
    calls.push(write("w"));
    calls.extend(["r04", "r05"].map(|tag| read(tag, tag)));
    let mut conversation = Gated::asking(calls, &board);

    let ending = played(&mut conversation, async {
        board.wrote_all(&["end r02", "end r03"]).await;
        for _turn in 0..64 {
            tokio::task::yield_now().await;
        }
        let early = board.lines();
        let past_the_write = ["start w", "start r04", "start r05"];
        assert!(
            !early
                .iter()
                .any(|line| past_the_write.contains(&line.as_str())),
            "nothing past the first group starts while one of its reads runs: {early:?}"
        );
        board.gate.add_permits(1);
    })
    .await;

    assert!(matches!(ending, Ending::Answered(ref said) if said == "done"));
    let at = |line: &str| board.at(line);
    assert!(
        at("end r01") < at("start w"),
        "the write waits for every read before it"
    );
    assert!(
        at("end w") < at("start r04"),
        "a read after the write waits for it"
    );
    assert!(
        at("end w") < at("start r05"),
        "a read after the write waits for it"
    );
    assert_eq!(conversation.results().len(), 6, "every call answered");
}
