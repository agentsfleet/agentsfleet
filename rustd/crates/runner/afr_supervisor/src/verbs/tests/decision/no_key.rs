//! A deployment nobody gave a decision key.

use af_core::id::Uuid7;
use afr_tools::{RunVerbs as _, Unanswered};

use super::{FENCING, FencedVerbs, Host, RUN_ID, input};
use crate::test_support::{Answer, plane};

/// `agentsfleetd` answers a key nobody has set with a 500, and a person reads why.
#[tokio::test]
async fn a_check_without_a_key_says_so_although_the_answer_is_a_server_error() {
    let (plane, _calls) = plane(|call| {
        Answer::Fail(crate::error::unavailable_with_body(
            call.verb,
            500,
            br#"{"error_code":"UZ-PROVIDER-009"}"#,
        ))
    });
    let (run, host) = (Uuid7::parse(RUN_ID).unwrap(), Host::new());
    let verbs = FencedVerbs::new(
        &plane,
        &run,
        FENCING,
        &host.halt,
        &host.stop,
        &host.decisions,
    );
    assert_eq!(
        verbs.durable_task_decision(input()).await.err(),
        Some(Unanswered::Refused(Some(
            af_core::error_code::PROVIDER_PLATFORM_KEY_MISSING
        )))
    );
}
