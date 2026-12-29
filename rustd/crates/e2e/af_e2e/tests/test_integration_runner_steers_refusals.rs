//! The steers that write nothing: the wrong target, a key a person
//! took, and a sender no longer installed; and a fleet's steer is never read
//! as a person's.
//!
//! Named `test_integration_*` like the rest of the live-service suite; run by
//! `make test-integration`.
#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test target: an unmet precondition should fail the test loudly, and a step \
              indexes the JSON it was answered"
)]

use afd_tenant::onboarding::Onboarding;
use afd_turns::Turns;
use afd_turns::view::{Filter, History, Steer, prefix_to_like, steer_actor};
use agentsfleetd::supervisor::Supervisor;
use serde_json::json;

use crate::steers::{ARCHIVED, Crew};

/// The person a direct message comes from.
const PERSON: &str = "user_fixture_person";

/// How many characters of the digest a fleet's operation id keeps.
const KEY_DIGEST_HEX: usize = 32;

/// The sender itself, a fleet of another workspace and an archived fleet are
/// each refused, with no turn written.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fleet_steer_refuses_self_other_workspace_and_inactive_targets() {
    let mut supervisor = Supervisor::new();
    let crew = Crew::boot(&mut supervisor).await;
    let foreign = crew.foreign("other-workspace-fleet").await;
    let archived = crew.sibling_as("archived-fleet", ARCHIVED).await;
    let (run, fence) = crew.speaking.run_seeded().await;
    let own = crew.run().fleet.clone();
    let own_rows = crew.turns(&own).await.len();

    let cases = [
        (&own, 409, "UZ-AGT-018", Some("self")),
        (&foreign, 404, "UZ-AGT-009", None),
        (&archived, 409, "UZ-AGT-012", Some("archived")),
    ];
    for (target, status, code, state) in cases {
        for intent in ["request", "acknowledgment"] {
            let (answered, refused) = crew
                .steer_as((&run, fence), target, intent, "scene the check")
                .await;
            assert_eq!(
                (answered, &refused["error_code"]),
                (status, &json!(code)),
                "{target}: {refused}"
            );
            if let Some(state) = state {
                assert_eq!(refused["current_state"], state, "{refused}");
            }
        }
    }
    assert_eq!(crew.turns(&own).await.len(), own_rows);
    for target in [&foreign, &archived] {
        assert!(crew.turns(target).await.is_empty(), "{target} was written");
    }
    crew.finish(supervisor).await;
}

/// Onboarding's first-steer read stays false after a fleet's
/// steer, and the person-steer filter returns no row for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fleet_steer_is_not_a_person_steer_to_onboarding_and_filters() {
    let mut supervisor = Supervisor::new();
    let crew = Crew::boot(&mut supervisor).await;
    let target = crew.sibling("steer-target").await;
    let (run, fence) = crew.speaking.run_seeded().await;
    let (status, answer) = crew.steer((&run, fence), &target, "scene the check").await;
    assert_eq!(status, 202, "{answer}");

    let scene = crew.run();
    let signals = Onboarding::new(scene.booted.database.clone())
        .signals(&scene.workspace, &scene.tenant)
        .await
        .expect("the onboarding read");
    assert!(
        !signals.has_steer_event,
        "a fleet's steer is not a person's first steer"
    );
    let filter = Filter {
        actor_like: Some(prefix_to_like("steer:")),
        since: None,
    };
    let rows = History::new(scene.booted.database.clone())
        .page_for_workspace(&scene.workspace, Some(&target), &filter, None, 50)
        .await
        .expect("the filtered read");
    assert!(rows.is_empty(), "{rows:?}");
    crew.finish(supervisor).await;
}

/// A person who took the operation id a fleet's steer derives
/// keeps it: the steer is a conflict, and the one row is the person's.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fleet_steer_refuses_a_key_a_person_took() {
    let mut supervisor = Supervisor::new();
    let crew = Crew::boot(&mut supervisor).await;
    let target = crew.sibling("steer-target").await;
    let (run, fence) = crew.speaking.run_seeded().await;
    let text = "open the fix";
    let digest = af_core::etag::sha256_hex(text.as_bytes());
    let operation = format!("{}:{}", crew.run().turn_id, &digest[..KEY_DIGEST_HEX]);

    let scene = crew.run();
    let turns = Turns::for_tests(scene.booted.database.clone(), scene.booted.bus.clone());
    let person = steer_actor(PERSON);
    Steer::new(turns)
        .append(
            &target,
            &scene.workspace,
            &person,
            r#"{"message":"open the fix"}"#,
            Some(&operation),
        )
        .await
        .expect("the person's message is admitted");

    let (status, refused) = crew.steer((&run, fence), &target, text).await;
    assert_eq!(
        (status, &refused["error_code"], &refused["current_state"]),
        (409, &json!("UZ-AGT-016"), &json!("admitted")),
        "{refused}"
    );
    let rows = crew.turns(&target).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].actor, person);
    crew.finish(supervisor).await;
}

/// A sender archived while its run is live steers nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fleet_steer_refuses_a_sender_that_is_no_longer_installed() {
    let mut supervisor = Supervisor::new();
    let crew = Crew::boot(&mut supervisor).await;
    let target = crew.sibling("steer-target").await;
    let (run, fence) = crew.speaking.run_seeded().await;
    let sender = crew.run().fleet.clone();
    crew.alter(
        "UPDATE fleet.fleets SET status = 'archived' WHERE id = $1",
        &sender,
    )
    .await;

    let (status, refused) = crew.steer((&run, fence), &target, "scene the check").await;
    assert_eq!(
        (status, &refused["error_code"]),
        (404, &json!("UZ-RUN-006")),
        "{refused}"
    );
    let rows = crew.turns(&target).await;
    assert!(rows.is_empty(), "{rows:?}");
    crew.finish(supervisor).await;
}
