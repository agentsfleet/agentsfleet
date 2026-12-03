//! A fresh run's default task source: the daemon's whenever it sends one,
//! and only a person's direct chat when it sends none.

use std::borrow::Cow;

use af_wire::run::TaskSource;
use af_wire::turn::TurnKind;
use serde_json::json;

use super::history_tests::with_history;
use super::task_source::initial_task_source;

#[test]
fn test_initial_task_source_prefers_server_derived_source_over_continuation_event() {
    let mut run = with_history(&[("fix PR #11 in linkwarden", "")]);
    run.event.event_type = TurnKind::Continuation;
    run.event.actor = Cow::Borrowed("continuation:turn-ask-2");
    run.event.request_json = Cow::Owned(
        json!({
            "message": "approved",
            "asked_turn_id": "turn-ask-2",
        })
        .to_string(),
    );
    // Without a server-derived task_source, a continuation yields None.
    assert!(initial_task_source(&run).is_none());

    // With server-derived task_source (including chained access continuations
    // or Slack human_message spans), initial_task_source returns it verbatim.
    run.task_source = Some(TaskSource {
        turn_id: "turn-ask-1".to_owned(),
        bytes: "fix PR #11 in linkwarden".len(),
    });
    assert_eq!(
        initial_task_source(&run).map(|source| (source.turn_id, source.bytes)),
        Some(("turn-ask-1".to_owned(), "fix PR #11 in linkwarden".len()))
    );

    // Direct fleet-started turn never seeds task_source when server sent None.
    run.task_source = None;
    run.event.event_type = TurnKind::Chat;
    run.event.actor = Cow::Borrowed("fleet:other-fleet");
    assert!(initial_task_source(&run).is_none());
}
