//! What the run verb does with a fleet's configured checkout repositories
//! (`fleet.repositories`) and GitHub workspace inheritance.

use super::seed::seed_provider_resolution;
use super::*;

use af_core::repair;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_multiple_checkout_repositories_are_delivered() {
    crate::support::install_subscriber();
    let fixtures = Fixtures::create().await;
    let seeded = ready(&fixtures).await;
    bind_repos(
        &fixtures,
        &seeded.fleet,
        &[
            ("agentsfleet/probe", Some("main")),
            ("agentsfleet/second", Some("dev")),
        ],
    )
    .await;
    let _default = seed_provider_resolution(&fixtures, &seeded.fleet).await;

    let assigned = assign(&fixtures, &seeded).await;
    let answer = drive(&fixtures, &seeded, assigned).await;

    let branch = repair::branch_for(seeded.turn_id.as_str());
    let delivered = answer
        .as_ref()
        .map_or_else(String::new, ToString::to_string);
    for expected in [
        branch.as_str(),
        "agentsfleet/probe",
        "agentsfleet/second",
        "\"dev\"",
    ] {
        assert!(
            delivered.contains(expected),
            "the delivery names no {expected}: {answer:?}"
        );
    }
    assert_eq!(
        terminal_of(&fixtures, &seeded.fleet, &seeded.turn_id).await,
        Some((STATUS_RECEIVED.to_owned(), String::new())),
        "a delivered event has not failed"
    );

    fixtures.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_configured_repository_delivers_repair_branch() {
    crate::support::install_subscriber();
    let fixtures = Fixtures::create().await;
    let seeded = ready(&fixtures).await;
    bind_repos(
        &fixtures,
        &seeded.fleet,
        &[("agentsfleet/probe", Some("main"))],
    )
    .await;
    let _default = seed_provider_resolution(&fixtures, &seeded.fleet).await;

    let assigned = assign(&fixtures, &seeded).await;
    let answer = drive(&fixtures, &seeded, assigned).await;

    let branch = repair::branch_for(seeded.turn_id.as_str());
    assert!(
        answer
            .as_ref()
            .is_some_and(|run| run.to_string().contains(&branch)),
        "the delivery carries this turn's repair branch {branch}: {answer:?}"
    );
    assert_eq!(
        terminal_of(&fixtures, &seeded.fleet, &seeded.turn_id).await,
        Some((STATUS_RECEIVED.to_owned(), String::new())),
        "a delivered event has not failed"
    );

    fixtures.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_restricted_github_withholds_repository_binding_and_mintable() {
    crate::support::install_subscriber();
    let fixtures = Fixtures::create().await;
    let seeded = ready(&fixtures).await;
    bind_repos(
        &fixtures,
        &seeded.fleet,
        &[("agentsfleet/probe", Some("main"))],
    )
    .await;
    fixtures
        .restrict_vault(&seeded.fleet, crate::grants::GITHUB)
        .await;
    let _default = seed_provider_resolution(&fixtures, &seeded.fleet).await;

    let assigned = assign(&fixtures, &seeded).await;
    let answer = drive(&fixtures, &seeded, assigned)
        .await
        .expect("a run still issues without github");

    assert_eq!(
        answer.pointer("/policy/repository_binding"),
        Some(&serde_json::Value::Null),
        "restricting github omits repository_binding: {answer}"
    );
    assert!(
        !answer.to_string().contains(repair::PREFIX),
        "no repair branch without github access: {answer}"
    );
    fixtures.cleanup().await;
}
