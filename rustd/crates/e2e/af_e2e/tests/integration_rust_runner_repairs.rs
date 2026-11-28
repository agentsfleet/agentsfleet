//! The write-bound fleets, end to end: each repairer reconciles, reads, and
//! writes through the Git Data API under the rules the daemon compiled for its
//! run — the one branch it named, a draft against the trusted base — with a
//! token minted through the real grant check and broker.
//!
//! Marked `#[ignore]` like the rest of the live-service suite. The runner builds
//! its sandboxes in Firecracker microVMs, so it runs on a KVM host: the CI
//! kernel job (`make test-integration-kvm`).
#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test target: an unmet precondition should fail the test loudly, and a step \
              indexes the JSON it just read"
)]

use af_wire::turn::TurnKind;
use afd_gate::policy::repair::branch_for;
use afr_tools::ToolErrorCode;
use agentsfleetd::supervisor::Supervisor;
use hyper::Method;
use serde_json::{Value, json};

use crate::definition_install::{Secret, install_definition};
use crate::definition_repair::{
    DIAGNOSIS_ONLY, DRAFT_URL, GITHUB, HEAD_SHA, Repo, file_at_head, github_auth, head_reads,
    routes, script,
};
use crate::definition_run::{assert_token_stayed_on_the_wire, body_at, posts, run_event};
use crate::fake_model::FakeModel;
use crate::https::{Reply, Route, Upstream};

/// `ci-repairer`'s binding.
const LINKWARDEN: Repo = Repo {
    name: "agentsfleet/linkwarden",
    base: "dev",
};
/// `incident-repairer`'s binding.
const AGENTSFLEET: Repo = Repo {
    name: "agentsfleet/agentsfleet",
    base: "main",
};
/// The incident repairer's telemetry hosts, each its approved secret's `host`.
const ELASTIC: &str = "demo.es.us-east-1.aws.elastic.cloud";
const GRAFANA: &str = "demo-grafana.internal";
const QUERY: &str = "/_query";
const ANNOTATIONS: &str = "/api/annotations";
/// Where the misdirected Elastic key is aimed, on Grafana's host.
const BULK: &str = "/_bulk";
/// The five Git Data writes and the draft, in the order a repair makes them.
const WRITES: [&str; 5] = ["git/blobs", "git/trees", "git/commits", "git/refs", "pulls"];

/// `repo`'s write paths, in [`WRITES`] order.
fn writes(repo: Repo) -> Vec<String> {
    WRITES.iter().map(|rest| repo.path(rest)).collect()
}

/// The reconcile query the run sent `repo` before writing, which must name
/// `branch` as the head it looked for.
fn assert_reconciled_for(repo: Repo, branch: &str, seen: &[crate::https::Seen]) {
    let owner = repo.name.split('/').next().unwrap_or_default();
    let reconcile = seen
        .iter()
        .find(|request| request.method == Method::GET && request.path == repo.path("pulls"))
        .expect("the scene reconciled before any write");
    assert!(
        reconcile.query.contains(&format!("head={owner}:{branch}")),
        "the reconcile looked for the daemon's branch: {}",
        reconcile.query
    );
}

/// A run's draft and ref went to the branch the daemon named for `turn_id`,
/// as a draft against `repo`'s base, and the model was told that branch.
fn assert_repaired_on_named_branch(
    repo: Repo,
    turn_id: &str,
    seen: &[crate::https::Seen],
    asked: &[crate::fake_model::Asked],
) {
    let branch = branch_for(turn_id);
    assert!(
        asked[0]
            .instructions
            .contains(&format!("repair branch: {branch}")),
        "the prompt carries the trusted repair context naming {branch}: {}",
        asked[0].instructions
    );
    assert_eq!(
        body_at(seen, &repo.path("git/refs"))["ref"],
        json!(format!("refs/heads/{branch}"))
    );
    let draft = body_at(seen, &repo.path("pulls"));
    assert_eq!(
        (&draft["head"], &draft["base"], &draft["draft"]),
        (&json!(branch), &json!(repo.base), &json!(true))
    );
    let refused = format!("[{}]", ToolErrorCode::RequestPolicyNotAllowed.as_str());
    let results = &asked.last().expect("the model was asked").results;
    assert!(
        results.iter().any(|result| result.starts_with(&refused)),
        "a ref outside the lock reaches the model as a refusal: {results:#?}"
    );
}

#[path = "integration_rust_runner_repairs/ci/tests.rs"]
mod ci;

/// The incident repairer's two telemetry credentials.
fn telemetry() -> [Secret; 2] {
    [
        Secret {
            name: "elastic",
            body: json!({"host": ELASTIC, "api_key": "es_fixture_key"}),
        },
        Secret {
            name: "grafana",
            body: json!({"host": GRAFANA, "token": "glsa_fixture_editor"}),
        },
    ]
}

/// Elastic's key sent to Grafana's host. An approved secret goes only to its
/// own `host`, so the policy refuses this before it leaves.
fn misdirected_key() -> Value {
    json!({"url": format!("https://{GRAFANA}{BULK}"), "method": "POST",
           "headers": {"Authorization": "ApiKey ${secrets.elastic.api_key}"}, "body": "{}"})
}

/// The telemetry, the compare and the head the repairer reads before writing.
fn incident_reads() -> Vec<Value> {
    let query =
        json!({"query": "FROM logs-* | WHERE service == \"api\" | STATS errors = COUNT(*)"});
    let mut reads = vec![
        json!({"url": format!("https://${{secrets.elastic.host}}{QUERY}"), "method": "POST",
               "headers": {"Authorization": "ApiKey ${secrets.elastic.api_key}",
                           "Content-Type": "application/json"},
               "body": query.to_string()}),
        json!({"url": format!("https://${{secrets.grafana.host}}{ANNOTATIONS}"),
               "headers": {"Authorization": "Bearer ${secrets.grafana.token}"}}),
        json!({"url": format!("https://{GITHUB}{}",
                              AGENTSFLEET.path(&format!("compare/main~1...{HEAD_SHA}"))),
               "headers": github_auth()}),
    ];
    reads.extend(head_reads(AGENTSFLEET));
    reads
}

/// GitHub, Elasticsearch and Grafana for one incident run, `contents`
/// answering the file read.
fn incident_upstream(contents: Reply) -> Vec<Route> {
    let mut all = routes(AGENTSFLEET, None, contents);
    all.extend([
        Route::new(
            ELASTIC,
            Method::POST,
            QUERY,
            vec![Reply::json(
                200,
                &json!({"columns": [{"name": "errors"}], "values": [[42]]}),
            )],
        ),
        Route::new(
            GRAFANA,
            Method::GET,
            ANNOTATIONS,
            vec![Reply::json(
                200,
                &json!([{"text": format!("deploy main@{HEAD_SHA}")}]),
            )],
        ),
        Route::new(
            GITHUB,
            Method::GET,
            &AGENTSFLEET.path(&format!("compare/main~1...{HEAD_SHA}")),
            vec![Reply::json(
                200,
                &json!({"files": [{"filename": crate::definition_repair::FILE}]}),
            )],
        ),
    ]);
    all
}

/// After a full read the incident repairer ships five writes
/// and one draft, each telemetry key going only to its own host; after a
/// partial read — the file answers 403 — it ends diagnosis-only and nothing
/// is written.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs live Postgres and NATS and a KVM host: make test-integration-kvm"]
async fn test_incident_repairer_ships_or_stops() {
    let mut supervisor = Supervisor::new();
    let scene = install_definition(&mut supervisor, "incident-repairer", &telemetry(), None).await;
    let upstream = Upstream::serve(incident_upstream(file_at_head())).await;
    let (model, transcript) = FakeModel::deciding(script(
        AGENTSFLEET,
        incident_reads(),
        vec![misdirected_key()],
    ));

    let settled = run_event(&scene, &scene.turn_id, &upstream, model).await;

    assert_eq!(settled.status, "processed");
    assert!(settled.answer.contains(DRAFT_URL), "{}", settled.answer);
    let (seen, asked) = (upstream.seen(), transcript.asked());
    let mut shipped = vec![QUERY.to_owned()];
    shipped.extend(writes(AGENTSFLEET));
    assert_eq!(posts(&seen), shipped);
    let refused = format!("[{}]", ToolErrorCode::CredentialHostNotAllowed.as_str());
    assert!(
        (asked.iter().flat_map(|turn| &turn.results)).any(|result| result.starts_with(&refused)),
        "the misdirected key was refused and the model read why: {asked:#?}"
    );
    assert!(
        !seen
            .iter()
            .any(|request| request.host == GRAFANA && request.path == BULK),
        "the refused request never reached the host"
    );
    let key = seen
        .iter()
        .find(|request| request.host == ELASTIC)
        .and_then(|request| request.headers.get("authorization"))
        .and_then(|value| value.to_str().ok());
    assert_eq!(key, Some("ApiKey es_fixture_key"));
    assert_repaired_on_named_branch(AGENTSFLEET, scene.turn_id.as_str(), &seen, &asked);
    assert_token_stayed_on_the_wire(&seen, &asked);

    let second = scene.enqueue_event(TurnKind::Chat).await;
    let forbidden = Reply::json(
        403,
        &json!({"message": "Resource not accessible by integration"}),
    );
    let partial = Upstream::serve(incident_upstream(forbidden)).await;
    let (model, transcript) =
        FakeModel::deciding(script(AGENTSFLEET, incident_reads(), Vec::new()));
    let settled = run_event(&scene, &second, &partial, model).await;
    let read = transcript
        .asked()
        .last()
        .map_or_default(|turn| turn.results.clone());
    assert_eq!(
        (settled.status.as_str(), settled.answer.as_str()),
        ("processed", DIAGNOSIS_ONLY),
        "{read:#?}"
    );
    let forbidden_read = format!("[{}]", ToolErrorCode::UpstreamStatus.as_str());
    assert!(
        read.iter()
            .any(|result| result.starts_with(&forbidden_read) && result.contains("Status: 403")),
        "the 403 reached the model as a failed read, which is what stopped it: {read:#?}"
    );
    assert_eq!(
        posts(&partial.seen()),
        [QUERY],
        "no write follows a partial read"
    );

    supervisor.shutdown().await;
    scene.cleanup().await;
}
