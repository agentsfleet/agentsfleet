//! Proves run-issue upload scoping for chat turns and checkpointed continuations.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

mod continuation;

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::{entropy::Entropy, secret::Kek};
use af_wire::turn::TurnKind;
use afd_db::test_util::{DefaultSeed, FleetSeed, PlatformDefault, TurnFacts, TurnSeed, mint_id};
use afd_fleet::durable_task::storage::{
    CheckpointKeys, CheckpointStorageConfig, R2CheckpointStore,
};
use afd_fleet::run::RunService;
use afd_vault::{Kind, SecretBody, SecretName, Vault};
use serde_json::{Value, json, value::RawValue};

use crate::seed::{self, MODEL, PROVIDER};
use crate::support::Fixtures;

pub(super) async fn insert_upload_row(
    fixtures: &Fixtures,
    workspace: &Uuid7,
    fleet: &Uuid7,
    name: &str,
) -> Uuid7 {
    let id = mint_id();
    let mut conn = fixtures.database.acquire().await.expect("db");
    let sql = "INSERT INTO fleet.uploads (id, workspace_id, fleet_id, name, media_type, \
               size_bytes, sha256, bucket_reference, stored_at, created_at, updated_at) \
               VALUES ($1, $2, $3, $4, 'application/pdf', 12, $5, 'ref', now(), now(), now())";
    sqlx::query(sql)
        .bind(&id)
        .bind(workspace)
        .bind(fleet)
        .bind(name)
        .bind("ab".repeat(32))
        .execute(&mut *conn)
        .await
        .expect("insert upload");
    id
}

async fn seed_upload_store(
    fixtures: &Fixtures,
    workspace: &Uuid7,
    kek: Arc<Kek>,
) -> R2CheckpointStore {
    let vault = Vault::new(fixtures.database.clone(), kek, Entropy::new());
    for (name, kind, body) in [
        (
            format!("model-{PROVIDER}"),
            Kind::ProviderKey,
            format!(r#"{{"provider":"{PROVIDER}","api_key":"sk-fixture-not-a-credential"}}"#),
        ),
        (
            "run-issue-r2".to_owned(),
            Kind::PlatformKey,
            r#"{"access_key_id":"k","secret_access_key":"s"}"#.to_owned(),
        ),
    ] {
        let raw = RawValue::from_string(body).expect("raw");
        vault
            .create(
                workspace,
                &SecretName::parse(&name).expect("n"),
                &SecretBody::parse(&raw, kind).expect("b"),
                fixtures.enrolled_at(),
            )
            .await
            .expect("vault secret");
    }
    let cfg = garde::Unvalidated::new(CheckpointStorageConfig {
        endpoint: "https://r2.example.test".to_owned(),
        bucket: "uploads-scope".to_owned(),
        credential_name: "run-issue-r2".to_owned(),
    })
    .validate()
    .expect("cfg");
    let keys = CheckpointKeys::new(
        fixtures.database.clone(),
        vault,
        af_wire::durable_task::CheckpointCipher::default(),
    );
    let http = afd_identity::direct(std::time::Duration::from_secs(5))
        .build()
        .expect("http");
    R2CheckpointStore::new(cfg, workspace.clone(), keys, http)
}

pub(super) async fn setup_plane(
    fixtures: &Fixtures,
    workspace: &Uuid7,
    tenant: &Uuid7,
) -> (PlatformDefault, RunService) {
    let kek = Arc::new(Kek::from_hex(crate::report_seed::FIXTURE_KEK_HEX).expect("kek"));
    fixtures
        .seed_wallet(tenant, crate::report_seed::DEEP_POOL)
        .await;
    fixtures.seed_model_rate(PROVIDER, MODEL).await;
    let store = seed_upload_store(fixtures, workspace, kek).await;
    let default = PlatformDefault::hold(
        &fixtures.database,
        DefaultSeed {
            provider: PROVIDER,
            source_workspace_id: workspace,
            model: MODEL,
            context_cap_tokens: 128_000,
            created_at: fixtures.enrolled_at(),
        },
    )
    .await;
    let mut plane = fixtures.plane();
    plane.turn_checkpoints = plane.turn_checkpoints.with_storage(Some(store));
    (default, plane)
}

pub(super) fn assert_upload_ids(body: &Value, expected_ids: &[&Uuid7]) {
    let uploads = body["uploads"].as_array().expect("uploads array");
    let actual: Vec<&str> = uploads.iter().filter_map(|u| u["id"].as_str()).collect();
    let want: Vec<&str> = expected_ids.iter().map(|id| id.as_str()).collect();
    assert_eq!(actual, want, "uploads mismatch: {uploads:?}");
    assert!(uploads.iter().all(|u| {
        u["url"]
            .as_str()
            .is_some_and(|url| url.starts_with("https://r2.example.test/"))
    }));
}

pub(super) async fn seed_foreign_upload(
    fixtures: &Fixtures,
    workspace: &Uuid7,
    tenant: &Uuid7,
) -> Uuid7 {
    let other_fleet = mint_id();
    FleetSeed::new(&other_fleet, workspace, tenant, "active")
        .insert(&mut *fixtures.database.acquire().await.expect("db"))
        .await
        .expect("other fleet");
    insert_upload_row(fixtures, workspace, &other_fleet, "x.pdf").await
}

pub(super) async fn enqueue_chat(
    fixtures: &Fixtures,
    fleet: &Uuid7,
    workspace: &Uuid7,
    req: Value,
) -> Uuid7 {
    crate::queue::enqueue(
        &fixtures.database,
        fleet,
        workspace,
        seed::ACTOR,
        TurnKind::Chat.as_str(),
        &req.to_string(),
        fixtures.enrolled_at(),
    )
    .await
}

pub(super) async fn assign_next(
    fixtures: &Fixtures,
    plane: &RunService,
    runner: &Uuid7,
    fleet: &Uuid7,
) -> (u64, Value) {
    let held = seed::select_fleet(&plane.runs, runner, fleet)
        .await
        .expect("held");
    let fence = held.fence.as_u64();
    let body = plane
        .assign_selected(held, runner, fixtures.enrolled_at())
        .await
        .expect("assign")
        .expect("run");
    (fence, body)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_run_is_given_links_for_its_own_fleets_uploads_alone() {
    let fixtures = Fixtures::create().await;
    let (fleet, workspace, tenant, [runner]) = seed::seeded_parts::<1>(&fixtures).await;
    let foreign = seed_foreign_upload(&fixtures, &workspace, &tenant).await;
    let own = insert_upload_row(&fixtures, &workspace, &fleet, "own.pdf").await;
    let (_default, plane) = setup_plane(&fixtures, &workspace, &tenant).await;
    let prior_req = json!({"message":"earlier","uploads":[own.as_str()]}).to_string();
    let kind = TurnFacts {
        actor: seed::ACTOR,
        event_type: TurnKind::Chat.as_str(),
        status: af_core::turn::status::PROCESSED,
    };
    TurnSeed::new(&fleet, &workspace, &mint_id(), kind)
        .request_json(&prior_req)
        .answer_text("ok")
        .at(fixtures.enrolled_at())
        .insert(&mut *fixtures.database.acquire().await.expect("db"))
        .await
        .expect("prior turn");
    enqueue_chat(
        &fixtures,
        &fleet,
        &workspace,
        json!({"message":"check","uploads":[own.as_str(), foreign.as_str()]}),
    )
    .await;
    let (_, body) = assign_next(&fixtures, &plane, &runner, &fleet).await;
    assert_upload_ids(&body, &[&own]);
    assert_eq!(
        body.pointer("/history/0/uploads/0/id")
            .and_then(Value::as_str),
        Some(own.as_str())
    );
    fixtures.cleanup().await;
}
