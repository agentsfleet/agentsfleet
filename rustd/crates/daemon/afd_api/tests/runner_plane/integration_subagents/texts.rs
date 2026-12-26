//! How much a fleet may tell a subagent: the one text ceiling for its prompts
//! and messages, and what a Postgres index holds for the names of its roles.

use af_core::clock;
use afd_auth::scope::ScopeSet;
use afd_db::config::DbRole;
use afd_db::test_util::{OwnedRows, TestDatabase, mint_id};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::seed::{SubagentSeed, seed_run};
use crate::harness::{Fleet, json_body, problem, send, text};

/// The most characters one text holds, and the most bytes one name does.
const TEXT: usize = 1_048_576;
const NAME: usize = 2_668;

/// A run's own subagent routes, asked with its fence and a fresh operation.
struct Asked<'a> {
    router: &'a axum::Router,
    seed: &'a SubagentSeed,
}

impl Asked<'_> {
    async fn post(&self, route: &str, call: u64, mut body: Value) -> axum::response::Response {
        let fields = body.as_object_mut().expect("an object");
        fields.insert("fencing_token".into(), json!(self.seed.fence));
        fields.insert("operation_id".into(), json!(mint_id().as_str()));
        fields.insert("call_number".into(), json!(call));
        let path = format!("/v1/runners/me/runs/{}/{route}", self.seed.run_id);
        let token = Some(self.seed.token.as_str());
        send(self.router, Method::POST, &path, token, &body.to_string()).await
    }

    /// Posts `body` and expects the sentence that names its broken field.
    async fn refused(&self, route: &str, call: u64, body: Value, names: &str) {
        let (status, code, detail) = problem(self.post(route, call, body).await).await;
        assert_eq!(
            (status, code.as_str()),
            (StatusCode::BAD_REQUEST, "UZ-REQ-001")
        );
        assert!(detail.starts_with(names), "{names}: {detail}");
    }
}

/// A name of `bytes` in digests, which no index compression shortens.
fn name(bytes: usize) -> String {
    let digests = (0_u8..64).map(|part| af_core::etag::sha256_hex(&[part]));
    digests.collect::<String>()[..bytes].to_owned()
}

// Value: protects=a fleet can hand a subagent as much as a person can hand the
// fleet; fails_when=a text below the ceiling is refused for its length or its
// body's size, or a name Postgres cannot index reaches the insert; seam=the
// routes over the live schema.
#[tokio::test]
async fn integration_subagent_texts_reach_the_ceiling_and_names_what_an_index_holds() {
    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let mut cleanup = OwnedRows::new(&lane);
    let now = clock::now();
    let seed = seed_run(&database, &mut cleanup, now).await;
    let router = Fleet::live(
        database.clone(),
        "runner_subagent_texts",
        ScopeSet::from_scopes(&[]),
    )
    .at(now)
    .with_live_runs(database.clone())
    .router();
    let asked = Asked {
        router: &router,
        seed: &seed,
    };
    // Each quote is two bytes once escaped, so the body is twice its text.
    let (longest, longer) = ("\"".repeat(TEXT), "\"".repeat(TEXT + 1));

    let role = |name: &str, prompt: &str| json!({"name": name, "description": longest, "system_prompt": prompt});
    let saved = asked
        .post("subagent_roles", 1, role(&name(NAME), &longest))
        .await;
    assert_eq!(saved.status(), StatusCode::CREATED);
    asked
        .refused(
            "subagent_roles",
            2,
            role(&name(NAME + 1), "p"),
            "name must be",
        )
        .await;
    asked
        .refused(
            "subagent_roles",
            3,
            role("r", &longer),
            "system_prompt must be",
        )
        .await;

    let start = |prompt: &str, role: &str| json!({"type_name": name(NAME), "role": role, "prompt": prompt, "workspace": "inherit"});
    let started = asked
        .post("subagents", 4, start(&longest, &name(NAME)))
        .await;
    assert_eq!(started.status(), StatusCode::CREATED);
    let started = json_body(started).await;
    let child = text(&started, "conversation_id").expect("the subagent's lane");
    asked
        .refused("subagents", 5, start(&longer, "r"), "prompt must be")
        .await;
    asked
        .refused("subagents", 6, start("p", &name(NAME + 1)), "role must be")
        .await;

    let tell = |message: &str| json!({"recipient_lane_id": child, "message": message});
    let told = asked.post("subagents/messages", 7, tell(&longest)).await;
    assert_eq!(told.status(), StatusCode::ACCEPTED);
    asked
        .refused("subagents/messages", 8, tell(&longer), "message must be")
        .await;

    cleanup.finish().await.expect("cleanup rows");
    database.close().await;
    lane.cleanup().await;
}
