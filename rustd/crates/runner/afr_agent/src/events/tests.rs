#![expect(
    clippy::panic,
    reason = "test module: one test fails for its own reason to prove the frame guard stands down"
)]

use std::time::Instant;

use af_wire::activity::ActivityFrame;
use guffbolt::{Listen as _, TextKind};

use super::Live;
use crate::fixture::{Frames, GITHUB_TOKEN, scrub};

/// Each chunk's text and sequence, in order.
fn chunks(frames: &[ActivityFrame<'_>]) -> Vec<(String, u64)> {
    frames
        .iter()
        .filter_map(|frame| match frame {
            ActivityFrame::FleetResponseChunk(chunk) => {
                Some((chunk.text.to_string(), chunk.stream_seq))
            }
            _other => None,
        })
        .collect()
}

#[test]
fn should_hold_a_secret_split_across_chunks_and_drop_its_head_at_the_end() {
    let scrub = scrub();
    let frames = Frames::default();
    let sink = frames.sink();
    let live = Live::new(&sink, &scrub, Instant::now());
    let (head, tail) = GITHUB_TOKEN.split_at(4);

    live.text(TextKind::Answer, &format!("a {head}"));
    live.text(TextKind::Answer, &format!("{tail} b {head}"));
    live.end();
    live.text(TextKind::Answer, "c");

    assert_eq!(
        chunks(&frames.taken()),
        [
            ("a ".to_owned(), 0),
            ("«secret:github.token» b ".to_owned(), 1),
            ("c".to_owned(), 2)
        ]
    );
}

#[test]
fn should_stream_no_reasoning_once_it_is_hidden_and_still_stream_the_answer() {
    let scrub = scrub();
    let frames = Frames::default();
    let sink = frames.sink();
    let mut live = Live::new(&sink, &scrub, Instant::now());
    live.hide_reasoning();

    live.text(TextKind::Reasoning, "private thought ");
    live.text(TextKind::Answer, "answer ");

    assert_eq!(chunks(&frames.taken()), [("answer ".to_owned(), 0)]);
}

#[test]
fn should_send_nothing_for_a_chunk_held_whole() {
    let scrub = scrub();
    let frames = Frames::default();
    let sink = frames.sink();
    let live = Live::new(&sink, &scrub, Instant::now());

    live.text(TextKind::Reasoning, &GITHUB_TOKEN[..3]);

    assert!(frames.taken().is_empty(), "no frame and no sequence spent");
}

#[test]
#[should_panic(expected = "frames emitted and never read")]
fn the_frame_guard_fails_a_test_that_leaves_a_frame_unread() {
    let scrub = scrub();
    let frames = Frames::default();
    let sink = frames.sink();
    let live = Live::new(&sink, &scrub, Instant::now());

    live.text(TextKind::Answer, "said and never asserted");
}

/// What a test failing for its own reason panics with.
const OWN_FAILURE: &str = "the test's own assertion failed";

/// The guard stands down while a test is already failing: a second panic
/// during the unwind would abort the whole suite and hide the first.
#[test]
#[should_panic(expected = "the test's own assertion failed")]
fn the_frame_guard_stands_down_while_a_test_is_already_failing() {
    let scrub = scrub();
    let frames = Frames::default();
    let sink = frames.sink();
    let live = Live::new(&sink, &scrub, Instant::now());

    live.text(TextKind::Answer, "said and never asserted");
    std::panic::panic_any(OWN_FAILURE);
}

#[test]
fn with_minted_masks_runtime_minted_tokens_in_streamed_text() {
    let scrub = scrub();
    let frames = Frames::default();
    let sink = frames.sink();
    let minted_scrub =
        af_secrets::Scrub::of([("github.token".to_owned(), "ghs_minted_live_token_999")])
            .unwrap_or_else(|_| unreachable!());
    let minted = af_egress::MintedMask::from_scrub(minted_scrub);
    let live = Live::new(&sink, &scrub, Instant::now()).with_minted(&minted);

    live.text(TextKind::Answer, "hello ghs_minted_live_token_999 world ");

    let sent = chunks(&frames.taken());
    assert_eq!(sent.len(), 1);
    assert!(
        sent.first()
            .is_some_and(|(text, _)| !text.contains("ghs_minted_live_token_999"))
    );
}
