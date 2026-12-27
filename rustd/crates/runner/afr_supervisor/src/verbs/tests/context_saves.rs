//! A conversation's saves: the run's own fence, and how a refusal reads.

use af_core::error_code;
use af_core::id::Uuid7;
use afr_tools::{RunVerbs as _, Unanswered};

use super::{FencedVerbs, Host};
use crate::client::Verb;
use crate::error;
use crate::test_support::{Answer, FENCING, RUN_ID, plane};

/// A save the daemon refused over the stream reaches the tool with the code
/// it named, as an HTTP refusal does.
#[tokio::test]
async fn a_context_save_refused_over_the_stream_keeps_its_code() {
    let (plane, _calls) = plane(|call| {
        assert_eq!(call.verb, Verb::ContextSave);
        Answer::Fail(error::refused(
            call.verb,
            409,
            Some(error_code::RUN_STALE_FENCING_TOKEN),
        ))
    });
    let run = Uuid7::parse(RUN_ID).unwrap();
    let host = Host::new();
    let verbs = FencedVerbs::new(
        &plane,
        &run,
        FENCING,
        &host.halt,
        &host.stop,
        &host.decisions,
    );
    let saved = verbs
        .context_save(af_wire::context::ContextSaveRequest {
            fencing_token: 0,
            resource_version: 3,
            checkpoint: serde_json::json!({}),
        })
        .await;
    assert_eq!(
        saved.map(|response| response.resource_version),
        Err(Unanswered::Refused(Some(
            error_code::RUN_STALE_FENCING_TOKEN
        )))
    );
}

/// A save carries the run's own fence whatever the loop named, and one the
/// daemon could not take is unreachable.
#[tokio::test(start_paused = true)]
async fn a_context_save_carries_the_run_fence_and_an_unavailable_one_is_unreachable() {
    let (plane, mut calls) = plane(|call| Answer::Fail(error::unavailable(call.verb, 503)));
    let run = Uuid7::parse(RUN_ID).unwrap();
    let host = Host::new();
    let verbs = FencedVerbs::new(
        &plane,
        &run,
        FENCING,
        &host.halt,
        &host.stop,
        &host.decisions,
    );
    let saved = verbs
        .context_save(af_wire::context::ContextSaveRequest {
            fencing_token: 0,
            resource_version: 3,
            checkpoint: serde_json::json!({}),
        })
        .await;
    assert_eq!(
        saved.map(|response| response.resource_version),
        Err(Unanswered::Unreachable)
    );
    let sent = crate::test_support::drain(&mut calls);
    let body: serde_json::Value =
        serde_json::from_slice(sent.first().unwrap().body.as_ref().unwrap()).unwrap();
    assert_eq!(body.get("fencing_token"), Some(&serde_json::json!(FENCING)));
    assert_eq!(body.get("resource_version"), Some(&serde_json::json!(3)));
}
