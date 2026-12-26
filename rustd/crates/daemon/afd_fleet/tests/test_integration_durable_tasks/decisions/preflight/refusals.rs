//! A pull request when GitHub is restricted on the fleet is refused before any
//! GitHub read, and an inaccessible or unknown repository is refused cleanly.

use super::{
    Case, Decisions, DurableTaskBindingItem, DurableTaskBindingsInput, DurableTaskRequestedTarget,
    checkpoint_server, error_code, exercise, github_authority, proposed, storage, valid,
};
use afd_fleet::durable_task::DurableTaskLifecycle as _;
use afd_fleet::test_util::github;
use serde_json::json;

fn retargeted(
    input: &DurableTaskBindingsInput,
    repository: &str,
    number: u32,
) -> DurableTaskBindingsInput {
    let mut input = input.clone();
    if let Some(DurableTaskBindingItem::NewWork { target, .. }) = input.items.first_mut() {
        *target = DurableTaskRequestedTarget::ExistingPr {
            repository: repository.to_owned(),
            number,
        };
    }
    input
}

// Value: protects=a fleet with `github` restricted cannot preflight any pull
// request and performs zero GitHub network calls; fails_when=durable-task read
// minting ignores `fleet.access_restrictions`; seam=the production interpret
// verb over live Postgres, real storage and a GitHub origin that must see no
// request.
#[tokio::test]
async fn a_pull_request_is_refused_before_github_read_when_github_is_restricted() {
    exercise(async |case: &Case| {
        let mut fixture = Decisions::create(case).await;
        let objects = checkpoint_server::Server::start().await;
        storage::configure(&mut fixture, &objects).await;
        let remote = github::Server::start(vec![]).await;
        let tasks = github_authority::publisher(&fixture, &remote).await;
        case.held
            .fixtures
            .restrict_vault(&case.held.fleet, "github")
            .await;
        let input = proposed(&fixture).await;
        let before = case.counts().await;
        let refused = tasks
            .interpret(case.run(), &valid(input))
            .await
            .expect_err("restricted github must be refused before any network request");
        assert_eq!(refused.code(), error_code::DURABLE_TASK_INVALID_TARGET);
        assert_eq!(case.counts().await, before, "no task was created");
        drop(remote);
        objects.finish().await;
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}

// Value: protects=an unknown or uninstalled repository returning 404 from
// GitHub fails preflight as an invalid target rather than uncertain effect;
// fails_when=preflight treats GitHub 404 as EffectUncertain; seam=the
// production interpret verb over live Postgres, real storage and a scripted
// GitHub 404 reply.
#[tokio::test]
async fn a_pull_request_in_an_uninstalled_repository_is_refused() {
    exercise(async |case: &Case| {
        let mut fixture = Decisions::create(case).await;
        let objects = checkpoint_server::Server::start().await;
        storage::configure(&mut fixture, &objects).await;
        let remote = github::Server::start(vec![json!({
            "fixture_request": {"method": "GET", "path": "/repos/example/other/pulls/101"},
            "response": {"fixture_http_status": 404, "fixture_http_body": {"message": "Not Found"}},
        })])
        .await;
        let tasks = github_authority::publisher(&fixture, &remote).await;
        let input = proposed(&fixture).await;
        let before = case.counts().await;
        let refused = tasks
            .interpret(case.run(), &valid(retargeted(&input, "example/other", 101)))
            .await
            .expect_err("uninstalled repository must be refused as an invalid target");
        assert_eq!(refused.code(), error_code::DURABLE_TASK_INVALID_TARGET);
        assert_eq!(case.counts().await, before, "no task was created");
        remote.finish().await;
        objects.finish().await;
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}
