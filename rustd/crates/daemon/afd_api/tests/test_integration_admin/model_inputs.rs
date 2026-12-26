//! Patched `inference.inputs` on a platform model flow into the next issued run's policy.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use af_core::id::Uuid7;
use af_core::turn::status;
use af_crypto::aad::Aad;
use af_crypto::entropy::Entropy;
use af_crypto::envelope::Sealer;
use af_crypto::secret::Kek;
use af_wire::inference::InputKind;
use af_wire::run::TaggedRun;
use af_wire::turn::TurnKind;
use afd_auth::scope::{Scope, ScopeSet};
use afd_db::test_util::{FleetSeed, RunnerPolicy, RunnerSeed, WalletSeed, mint_id};
use afd_fleet::run::{RunService, Runs};
use futures_util::FutureExt as _;
use http::{Method, StatusCode};
use jiff::Timestamp;
use serde_json::json;

use super::{Fixture, Fleet, SUBJECT, harness, send};

/// Key encrypting the fixture provider secret and read by the test `RunService`.
const KEK_BYTES: [u8; 32] = [0x42; 32];

/// Placement tag shared by this test's runner and fleets.
const TAG: &str = "model-inputs";

/// Funded balance so the billing gate admits the run.
const WALLET_BALANCE: i64 = 1_000_000_000;

/// `PATCH /v1/admin/models/{id}` sets `["text"]` and the next issued run's
/// policy carries `["text"]` rather than falling back to default.
#[tokio::test]
async fn patched_inputs_reach_the_runs_policy() {
    let fixture = Fixture::create().await;
    let result = AssertUnwindSafe(exercise(&fixture)).catch_unwind().await;
    fixture.cleanup().await;
    if let Err(failure) = result {
        std::panic::resume_unwind(failure);
    }
}

fn text_only_patch_body() -> serde_json::Value {
    json!({
        "metadata": {
            "display_name": "Text only fixture",
            "context_cap_tokens": 200_000,
            "context_source_url": "https://fixtures.agentsfleet.net/models",
            "context_verified_at": "2026-10-18T00:00:00Z",
            "advanced": false
        },
        "prices": [{
            "effective_from": "2026-10-01T00:00:00Z",
            "effective_until": null,
            "prompt_tokens_above": 0,
            "input_nanos_per_mtok": "5",
            "cached_input_nanos_per_mtok": "1",
            "cache_write_nanos_per_mtok": null,
            "cache_write_5m_nanos_per_mtok": null,
            "cache_write_1h_nanos_per_mtok": null,
            "output_nanos_per_mtok": "25",
            "source_url": "https://fixtures.agentsfleet.net/pricing",
            "verified_at": "2026-10-18T00:00:00Z",
            "conditions": ""
        }],
        "inference": {
            "api": "chat",
            "base_url": "https://models.example.com/v1",
            "max_output_tokens": 4096,
            "inputs": ["text"]
        }
    })
}

async fn assert_run_inputs(
    fixture: &Fixture,
    plane: &RunService,
    runner: &Uuid7,
    name: &str,
    now: Timestamp,
    expected: &[InputKind],
) {
    let run = issue_next_run(fixture, plane, runner, name, now).await;
    assert_eq!(
        run.policy.inference.as_ref().expect("run inference").inputs,
        expected
    );
}

async fn admin_router(fixture: &Fixture) -> axum::Router {
    let router = Fleet::live(
        fixture.database.clone(),
        SUBJECT,
        ScopeSet::from_scopes(&Scope::ALL),
    )
    .with_live_api_key(&fixture.token, SUBJECT)
    .with_platform_admin(fixture.workspace.clone())
    .router();
    let set_default = send(
        &router,
        Method::PUT,
        "/v1/admin/platform-keys",
        Some(&fixture.token),
        &fixture.platform_key_body(),
    )
    .await;
    assert_eq!(set_default.status(), StatusCode::OK);
    router
}

async fn exercise(fixture: &Fixture) {
    fixture.seed().await;
    let now = Timestamp::now();
    let kek = Arc::new(Kek::from_bytes(KEK_BYTES));
    seed_provider_secret(fixture, &kek).await;
    let router = admin_router(fixture).await;
    let runner = seed_runner(fixture, now).await;
    let plane = build_run_service(fixture, &kek).await;

    assert_run_inputs(
        fixture,
        &plane,
        &runner,
        "model-inputs-before",
        now,
        &[InputKind::Text, InputKind::Image],
    )
    .await;
    let patched = send(
        &router,
        Method::PATCH,
        &format!("/v1/admin/models/{}", fixture.platform_model_row),
        Some(&fixture.token),
        &text_only_patch_body().to_string(),
    )
    .await;
    assert_eq!(patched.status(), StatusCode::OK);
    assert_run_inputs(
        fixture,
        &plane,
        &runner,
        "model-inputs-after",
        now,
        &[InputKind::Text],
    )
    .await;
}

async fn seed_provider_secret(fixture: &Fixture, kek: &Kek) {
    let payload = json!({
        "provider": fixture.provider,
        "api_key": "sk-fixture-model-inputs",
        "model": fixture.platform_model,
    })
    .to_string();
    let sealed = Sealer::new()
        .seal(
            kek,
            &Aad::new(fixture.workspace.as_str(), &fixture.provider),
            payload.as_bytes(),
        )
        .expect("provider credential seals");

    let mut connection = fixture.database.acquire().await.expect("an API connection");
    WalletSeed::new(&fixture.tenant, WALLET_BALANCE)
        .insert(&mut *connection)
        .await
        .expect("funded wallet seeds");
    sqlx::query(
        "INSERT INTO vault.secrets \
           (id, workspace_id, key_name, kek_version, dek_ciphertext, dek_nonce, \
            dek_tag, secret_nonce, secret_ciphertext, secret_tag, created_at, updated_at, \
            meta_kind, meta_provider, meta_has_key) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, now(), now(), \
                 'provider_key', $3, TRUE)",
    )
    .bind(mint_id())
    .bind(&fixture.workspace)
    .bind(&fixture.provider)
    .bind(sealed.kek_version())
    .bind(sealed.wrapped_dek())
    .bind(sealed.dek_nonce().as_slice())
    .bind(sealed.dek_tag().as_slice())
    .bind(sealed.payload_nonce().as_slice())
    .bind(sealed.payload_ciphertext())
    .bind(sealed.payload_tag().as_slice())
    .execute(&mut *connection)
    .await
    .expect("provider secret seeds");
}

async fn seed_runner(fixture: &Fixture, now: Timestamp) -> Uuid7 {
    let runner = mint_id();
    let mut connection = fixture.database.acquire().await.expect("an API connection");
    RunnerSeed::new(
        &runner,
        afd_state::sql::RUNNER_STATUS_ACTIVE,
        RunnerPolicy {
            sandbox_tier: "firecracker",
            network_policy: "deny_all_egress",
        },
    )
    .labels(r#"["model-inputs"]"#)
    .workers(2)
    .seen(now)
    .at(now)
    .insert(&mut *connection)
    .await
    .expect("runner seeds");
    runner
}

async fn build_run_service(fixture: &Fixture, kek: &Arc<Kek>) -> RunService {
    let bus = harness::bus().await;
    let database = fixture.database.clone();
    RunService {
        runs: Runs::new(database.clone(), bus, Entropy::new()),
        durable_task_reports: None,
        turn_checkpoints: afd_fleet::run::turn_checkpoint::TurnCheckpoints::new(
            afd_fleet::durable_task::storage::CheckpointKeys::new(
                database.clone(),
                afd_vault::Vault::new(database.clone(), Arc::clone(kek), Entropy::new()),
                af_wire::durable_task::CheckpointCipher::default(),
            ),
        ),
        accounts: afd_billing::Accounts::new(database.clone()),
        biller: Arc::new(afd_billing::ledger::LedgerBiller::new(database.clone())),
        memories: afd_memory::Memories::new(database.clone(), Entropy::new()),
        providers: afd_credential::provider::Providers::new(
            database.clone(),
            Arc::clone(kek),
            Entropy::new(),
        ),
        vault: afd_vault::Vault::new(database.clone(), Arc::clone(kek), Entropy::new()),
        broker: Arc::new(afd_credential::credential::Broker::new(
            Arc::new(afd_credential::secrets::Registry::default()),
            Arc::new(afd_credential::credential::Vendors::new(
                database.clone(),
                afd_credential::credential::platform::Platform::empty(),
                afd_identity::direct(af_core::timing::STREAM_ANSWER_TIMEOUT)
                    .build()
                    .expect("unused vendor boundary"),
            )),
        )),
        restrictions: afd_approval::AccessRestrictions::new(database.clone(), Entropy::new()),
        thread: Arc::new(afd_fleet::run::history::Conversations::new(database)),
    }
}

async fn seed_queued_turn(fixture: &Fixture, name: &str) {
    let fleet = mint_id();
    let turn = mint_id();
    let mut connection = fixture.database.acquire().await.expect("an API connection");
    FleetSeed::new(
        &fleet,
        &fixture.workspace,
        &fixture.tenant,
        afd_state::sql::FLEET_STATUS_ACTIVE,
    )
    .name(name)
    .tags(&[TAG])
    .insert(&mut *connection)
    .await
    .expect("fleet seeds");
    sqlx::query(
        "WITH ins AS ( \
             INSERT INTO loops.active_turns \
               (id, thread_id, fleet_id, workspace_id, producer, producer_key, payload_digest, \
                actor, kind, status, request_json, created_at, updated_at) \
             VALUES ($1, $2, $2, $3, 'steer', $1, 'fixture', $4, $5, $6, $7::jsonb, now(), now()) \
             RETURNING thread_id, created_at \
         ) \
         UPDATE loops.threads l \
         SET ready_at = COALESCE(l.ready_at, ins.created_at), updated_at = now() \
         FROM ins \
         WHERE l.id = ins.thread_id",
    )
    .bind(&turn)
    .bind(&fleet)
    .bind(&fixture.workspace)
    .bind(SUBJECT)
    .bind(TurnKind::Chat.as_str())
    .bind(status::QUEUED)
    .bind(r#"{"message":"ping"}"#)
    .execute(&mut *connection)
    .await
    .expect("queued turn seeds");
}

async fn issue_next_run(
    fixture: &Fixture,
    plane: &RunService,
    runner: &Uuid7,
    name: &str,
    now: Timestamp,
) -> af_wire::run::RunPayload<'static> {
    seed_queued_turn(fixture, name).await;
    let acquired = plane
        .runs
        .select(runner, &[])
        .await
        .expect("select succeeds")
        .expect("seeded fleet is selectable");
    let answer = plane
        .assign_selected(acquired, runner, now)
        .await
        .expect("run assignment succeeds")
        .expect("run is admitted");
    let raw: &'static str = Box::leak(answer.to_string().into_boxed_str());
    let TaggedRun::Fleet(run) =
        serde_json::from_str::<TaggedRun<'static>>(raw).expect("tagged fleet run");
    *run
}
