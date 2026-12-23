//! A batch of read-only calls starts a waiting call as soon as any running
//! one ends, keeps its outputs in the order the model asked, and answers a
//! stop with the outputs before its first unfinished call.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::StreamExt as _;
use futures_util::stream::{self, BoxStream};
use guffbolt::{
    Call, CallEnd, CallOutcome, CallRef, Chunk, Conversation, DriveState, End, Ending, Input,
    Inputs, Listen, MAX_PARALLEL_READ_CALLS, Message, Model, Observe, Part, Plain, Request,
    TextKind, ToolFuture, ToolOutput, ToolSpec, Transcript, Window, drive,
};
use serde_json::{Value, json};
use tokio::sync::{Notify, Semaphore};
use tokio_util::sync::CancellationToken;
use tracing::Span;

use crate::script::Failure;

/// How long a case may take before it is called stuck. A batch that waits on
/// its slow call before it starts the next one never ends on its own.
const GUARD: Duration = Duration::from_secs(5);

/// A read-only call tagged `tag`, with the id `id`.
fn read(id: &str, tag: &str) -> Call {
    Call {
        id: id.to_owned(),
        name: "file_read".to_owned(),
        arguments: json!({"tag": tag}),
    }
}

/// A call that writes, tagged `tag`.
fn write(tag: &str) -> Call {
    Call {
        id: tag.to_owned(),
        name: "file_write".to_owned(),
        arguments: json!({"tag": tag}),
    }
}

/// What a call's arguments tag it.
fn tag_of(call: &Call) -> &str {
    call.arguments
        .get("tag")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// What the call tagged `tag` answers: long enough that a byte lost or lent
/// to another call shows.
fn answer_of(tag: &str) -> String {
    format!("{tag}:{}", tag.repeat(512))
}

/// A model that asks for one step of calls, ids as written, then answers.
#[derive(Debug)]
struct Asks(Mutex<VecDeque<Vec<Call>>>);

impl Model for Asks {
    type Error = Failure;

    fn measure(&self, _request: Request<'_>) -> Result<u64, Failure> {
        Ok(0)
    }

    fn stream<'a>(&'a self, _request: Request<'a>) -> BoxStream<'a, Result<Chunk, Failure>> {
        let answer = || {
            vec![Ok(Chunk::Text {
                kind: TextKind::Answer,
                text: "done".to_owned(),
            })]
        };
        let asked = held(&self.0).pop_front();
        let chunks: Vec<Result<Chunk, Failure>> = asked.map_or_else(answer, |calls| {
            calls.into_iter().map(Chunk::Call).map(Ok).collect()
        });
        stream::iter(chunks)
            .chain(stream::iter([Ok(Chunk::End(End::default()))]))
            .boxed()
    }

    fn inputs(&self) -> Inputs {
        Inputs::TEXT
    }
}

fn held<T>(lock: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the calls did, the gate the held ones wait at, and what the observer
/// heard of each.
#[derive(Debug)]
struct Board {
    /// `start <tag>` and `end <tag>`, in the order they happened.
    lines: Mutex<Vec<String>>,
    /// Woken at every line, so a case waits for one without polling.
    wrote: Notify,
    running: AtomicUsize,
    peak: AtomicUsize,
    /// The tags that wait at `gate` before they answer.
    waits: Vec<&'static str>,
    gate: Semaphore,
    /// Each call the observer heard start.
    started: Mutex<Vec<String>>,
    /// Each call the observer heard end: its tag, its place in the step and
    /// how it ended.
    ended: Mutex<Vec<(String, u64, CallOutcome)>>,
}

impl Board {
    fn holding(waits: &[&'static str]) -> Arc<Self> {
        Arc::new(Self {
            lines: Mutex::new(Vec::new()),
            wrote: Notify::new(),
            running: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
            waits: waits.to_vec(),
            gate: Semaphore::new(0),
            started: Mutex::new(Vec::new()),
            ended: Mutex::new(Vec::new()),
        })
    }

    fn note(&self, line: String) {
        held(&self.lines).push(line);
        self.wrote.notify_waiters();
    }

    fn lines(&self) -> Vec<String> {
        held(&self.lines).clone()
    }

    /// Where `line` sits among the lines, when it was written.
    fn at(&self, line: &str) -> Option<usize> {
        held(&self.lines).iter().position(|written| written == line)
    }

    /// Returns once every one of `lines` was written. The cases run on one
    /// thread, so no line is written between the look and the wait.
    async fn wrote_all(&self, lines: &[&str]) {
        while !lines.iter().all(|line| self.at(line).is_some()) {
            self.wrote.notified().await;
        }
    }

    /// One call's work: noted, counted, and held at the gate when its tag
    /// waits there.
    async fn work(&self, tag: &str) -> ToolOutput {
        self.note(format!("start {tag}"));
        let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(now, Ordering::SeqCst);
        if self.waits.contains(&tag) {
            // Closed by no case, so the permit always comes.
            drop(self.gate.acquire().await);
        } else {
            tokio::task::yield_now().await;
        }
        self.running.fetch_sub(1, Ordering::SeqCst);
        self.note(format!("end {tag}"));
        ToolOutput::succeeded(answer_of(tag))
    }
}

impl Listen for Board {}

impl Observe<Failure> for Board {
    type Call = String;

    fn call_started(&self, call: &Call) -> (String, Span) {
        let tag = tag_of(call).to_owned();
        held(&self.started).push(tag.clone());
        (tag, Span::none())
    }

    fn call_ended(&self, kept: String, end: CallEnd<'_>) {
        let outcome = end.outcome();
        held(&self.ended).push((kept, end.at.index, outcome));
    }
}

/// A conversation whose one step is `calls`, each doing its board's work.
struct Gated {
    model: Asks,
    transcript: Transcript,
    stop: CancellationToken,
    board: Arc<Board>,
}

impl Gated {
    fn asking(calls: Vec<Call>, board: &Arc<Board>) -> Self {
        let mut transcript = Transcript::default();
        transcript.push(Message::user("read them"));
        Self {
            model: Asks(Mutex::new(VecDeque::from([calls]))),
            transcript,
            stop: CancellationToken::new(),
            board: Arc::clone(board),
        }
    }

    /// Each tool result kept, in order: the call id it answers and its text.
    fn results(&self) -> Vec<(String, String)> {
        let kept = self.transcript.messages().iter();
        kept.filter_map(|message| match message {
            Message::ToolResult { call_id, parts } => {
                let text: String = parts.iter().filter_map(Part::as_text).collect();
                Some((call_id.clone(), text))
            }
            _other => None,
        })
        .collect()
    }
}

impl Conversation for Gated {
    type Failure = Failure;
    type Model = Asks;
    type Observer = Board;

    fn transcript(&mut self) -> &mut Transcript {
        &mut self.transcript
    }
    fn take_input(&mut self) -> impl Future<Output = Vec<Input>> {
        std::future::ready(Vec::new())
    }
    fn model(&self) -> &Asks {
        &self.model
    }
    fn observer(&self) -> &Board {
        &self.board
    }
    fn offered(&self) -> Vec<ToolSpec<'_>> {
        Vec::new()
    }
    fn request<'a>(&'a self, window: &'a Window, tools: &'a [ToolSpec<'a>]) -> Request<'a> {
        Request {
            model: "asks",
            instructions: "test",
            messages: &window.messages,
            tools,
            cache_key: "refill",
            max_output_tokens: None,
            single_attempt: false,
        }
    }
    fn dispatch<'a>(&'a self, call: &'a Call, _call_ref: &'a CallRef) -> ToolFuture<'a> {
        Box::pin(self.board.work(tag_of(call)))
    }
    fn stop(&self) -> &CancellationToken {
        &self.stop
    }
    fn silent(&self, cut: bool) -> Failure {
        Failure::Silent(cut)
    }
}

/// Drives `conversation` to its end while `direct` watches the board and
/// opens the gate or stops the loop. A case that gets stuck fails here.
async fn played(conversation: &mut Gated, direct: impl Future<Output = ()>) -> Ending<Failure> {
    let mut state = DriveState::default();
    let mut plain = Plain;
    let driven = drive(conversation, &mut plain, &mut state);
    let both = async { tokio::join!(driven, direct).0 };
    tokio::time::timeout(GUARD, both)
        .await
        .expect("the batch ends without waiting on a call it has no place for")
}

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
