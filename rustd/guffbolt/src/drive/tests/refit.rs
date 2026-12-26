//! A model call the conversation asks to refit: made once more, over a window
//! fitted anew, and never a third time.

use crate::extension::Plain;
use crate::step::Ending;

use super::drive;
use super::fixture::{Scripted, answered};
use super::script::{Cue, Failure, answer, calling, result};

#[tokio::test]
async fn a_failed_call_the_conversation_refits_is_made_again_over_a_new_window() {
    let mut run = Scripted::new([calling(1), Cue::Fail, answer("Done.")]);
    run.refits = Some(1);
    let ending = drive(&mut run, &mut Plain, &mut crate::DriveState::default()).await;

    assert_eq!(answered(&ending), Some("Done."));
    let sent = run.sent();
    assert_eq!(sent.len(), 3);
    assert_eq!(sent.get(1).map(Vec::len), Some(3), "the whole transcript");
    assert_eq!(
        sent.get(2),
        Some(&vec![result("call-1-0")]),
        "the same call, over the shorter window"
    );
    assert_eq!(run.messages().len(), 4, "the transcript loses nothing");
    assert_eq!(
        run.heard().get(4..),
        Some(
            &[
                "step 2 started",
                "step 2 failed",
                "step 2 started",
                "step 2 read",
                "loop answered after 2"
            ]
            .map(str::to_owned)[..]
        )
    );
}

#[tokio::test]
async fn a_refitted_call_that_fails_again_ends_the_loop() {
    let mut run = Scripted::new([Cue::Fail, Cue::Fail, answer("unreachable")]);
    run.refits = Some(1);
    let ending = drive(&mut run, &mut Plain, &mut crate::DriveState::default()).await;

    assert!(
        matches!(ending, Ending::Failed(Failure::Model)),
        "{ending:?}"
    );
    assert_eq!(run.sent().len(), 2);
}

#[tokio::test]
async fn a_failure_the_conversation_does_not_refit_ends_the_loop_at_once() {
    let mut run = Scripted::new([Cue::Fail, answer("unreachable")]);
    let ending = drive(&mut run, &mut Plain, &mut crate::DriveState::default()).await;

    assert!(
        matches!(ending, Ending::Failed(Failure::Model)),
        "{ending:?}"
    );
    assert_eq!(run.sent().len(), 1);
}
