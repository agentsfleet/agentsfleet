//! Dimension 4.4 — stale `fencing_token` on `POST /v1/runners/me/credentials/mint`
//! returns HTTP 409 `UZ-RUN-005` (`RUN_STALE_FENCING_TOKEN`, `current_state: "superseded"`)
//! with zero upstream provider calls (`M266_001` §4).
#![expect(
    clippy::expect_used,
    reason = "integration test fails loudly on unmet setup preconditions"
)]

use std::borrow::Cow;
use std::pin::Pin;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use af_core::{clock, error_code};
use af_crypto::{aad::Aad, entropy::Entropy, envelope::Sealer, secret::Kek};
use af_wire::runner::{
    AssignedPolicy, CapabilityReport, HeartbeatRequest, NetworkPolicy, RegisterRequest, SandboxTier,
};
use afd_auth::directory::Liveness;
use afd_credential::credential::{Ask, Broker, Exchanger, Outcome, outcome::Minted};
use afd_credential::secrets::{Connector, Registry};
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, OwnedRows, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_fleet::run::{RunService, Runs};
use afd_runner::Runners;
use http::{Method, StatusCode};
use serde_json::json;

use crate::harness::{self, Fleet, json_body, send};

/// Recording upstream credential exchanger proving zero provider calls occur on stale fence.
#[derive(Debug, Default)]
struct CountingExchanger {
    calls: AtomicUsize,
}

impl Exchanger for CountingExchanger {
    fn exchange<'a>(
        &'a self,
        _connector: &'a dyn Connector,
        _ask: Ask<'a>,
    ) -> Pin<Box<dyn Future<Output = Outcome> + Send + 'a>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::ready(Outcome::Ok(Minted {
            token: "ghs_fenced_mint_token".to_owned().into(),
            expires_at: clock::after(clock::now(), Duration::from_secs(300)),
            rotated_refresh_token: None,
        })))
    }
}

#[tokio::test]
async fn integration_mint_credential_rejects_stale_fencing_token() {
    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let tenant = mint_id();
    let workspace = mint_id();
    let fleet = mint_id();
    let tag = format!("mint-fence-{}", mint_id());
    let mut cleanup = OwnedRows::new(&lane);
    cleanup.record("DELETE FROM identity.tenants WHERE id = $1", &tenant);
    cleanup.record_text("DELETE FROM runner.runners WHERE labels ? $1::text", &tag);

    let now = clock::now();
    let kek = Arc::new(Kek::from_bytes([0x33; 32]));
    {
        let mut conn = database.acquire().await.expect("conn");
        TenantSeed::new(&tenant)
            .at(now)
            .insert(&mut *conn)
            .await
            .expect("tenant");
        WorkspaceSeed::new(&workspace, &tenant)
            .at(now)
            .insert(&mut *conn)
            .await
            .expect("workspace");
        let tags = [tag.as_str()];
        FleetSeed::new(
            &fleet,
            &workspace,
            &tenant,
            afd_state::FleetStatus::Active.as_str(),
        )
        .name("mint-fence-fleet")
        .tags(&tags)
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("fleet");

        // Approve the `github` integration grant with a valid read repository scope and store
        // its sealed handle + installation ownership row so valid mints reach the exchanger.
        let grant_id = mint_id();
        sqlx::query(
            "INSERT INTO connector.integration_grants \
             (id, fleet_id, service, grant_type, status, scope, requested_reason, approved_at, \
              created_at, updated_at) \
             VALUES ($1, $2, 'github', 'integration', 'approved', $3::jsonb, 'fixture', \
                     now(), now(), now())",
        )
        .bind(&grant_id)
        .bind(&fleet)
        .bind(r#"{"repositories":["agentsfleet/probe"],"access":"read"}"#)
        .execute(&mut *conn)
        .await
        .expect("seed approved github grant");

        let external_account_id = format!("{}", u64::from(std::process::id()) * 10_000 + 4242);
        let handle_json = format!(
            r#"{{"integration":"github","installation_id":{external_account_id}}}"#
        );
        let sealed = Sealer::new()
            .seal(
                &kek,
                &Aad::new(workspace.as_str(), "github"),
                handle_json.as_bytes(),
            )
            .expect("seal handle");
        let secret_id = mint_id();
        sqlx::query(
            "INSERT INTO vault.secrets \
             (id, workspace_id, key_name, dek_ciphertext, dek_nonce, dek_tag, \
              secret_nonce, secret_ciphertext, secret_tag, kek_version, created_at, updated_at) \
             VALUES ($1, $2, 'github', $3, $4, $5, $6, $7, $8, $9, now(), now())",
        )
        .bind(&secret_id)
        .bind(&workspace)
        .bind(sealed.wrapped_dek())
        .bind(sealed.dek_nonce().as_slice())
        .bind(sealed.dek_tag().as_slice())
        .bind(sealed.payload_nonce().as_slice())
        .bind(sealed.payload_ciphertext())
        .bind(sealed.payload_tag().as_slice())
        .bind(sealed.kek_version())
        .execute(&mut *conn)
        .await
        .expect("seed sealed github handle");

        let install_id = mint_id();
        sqlx::query(
            "INSERT INTO connector.installs \
             (id, provider, external_account_id, workspace_id, created_at, updated_at) \
             VALUES ($1, 'github', $2, $3, now(), now()) \
             ON CONFLICT (provider, external_account_id) DO UPDATE \
             SET workspace_id = EXCLUDED.workspace_id",
        )
        .bind(&install_id)
        .bind(&external_account_id)
        .bind(&workspace)
        .execute(&mut *conn)
        .await
        .expect("seed connector install");
    }

    let runners = Runners::new(database.clone(), Entropy::new());
    let registered = runners
        .register(
            &RegisterRequest {
                host_id: Cow::Owned(format!("{tag}-host")),
                assigned_policy: AssignedPolicy {
                    durable_tasks_enabled: false,
                    decision_model_id: None,
                    sandbox_tier: SandboxTier::Firecracker,
                    network_policy: NetworkPolicy::AllowAll,
                    registry_allowlist: Vec::new(),
                    worker_count: 1,
                },
                labels: vec![Cow::Borrowed(tag.as_str())],
            },
            "fixture:operator",
            now,
        )
        .await
        .expect("register runner");
    runners
        .heartbeat(
            &registered.runner_id,
            &HeartbeatRequest {
                capability_report: Some(CapabilityReport {
                    durable_tasks_v1: false,
                    build_id: None,
                    engine: af_wire::runner::SandboxEngine::Firecracker,
                    isolation: af_wire::runner::Isolation::HardwareVm,
                    kvm: af_wire::runner::Kvm::Usable,
                    sandboxes_max: None,
                }),
                ..afd_runner::NO_REPORT
            },
            None,
            now,
        )
        .await
        .expect("heartbeat runner");

    // Seed thread at fence = 2, run_stale at fence = 1 (superseded), and run_current at fence = 2.
    let run_stale = mint_id();
    let run_current = mint_id();
    let turn_id = mint_id();
    {
        let mut conn = database.acquire().await.expect("conn");
        sqlx::query(
            "INSERT INTO thread.threads \
             (id, fleet_id, last_runner_id, fencing_token, run_expires_at, created_at, updated_at) \
             VALUES ($1, $1, $2, 2, now() + interval '120 seconds', now(), now()) \
             ON CONFLICT (id) DO UPDATE \
             SET last_runner_id = EXCLUDED.last_runner_id, \
                 fencing_token = EXCLUDED.fencing_token, \
                 run_expires_at = EXCLUDED.run_expires_at",
        )
        .bind(&fleet)
        .bind(&registered.runner_id)
        .execute(&mut *conn)
        .await
        .expect("seed thread at fence 2");
        for (rid, fence) in [(&run_stale, 1i64), (&run_current, 2i64)] {
            sqlx::query(
                "INSERT INTO thread.runs \
                 (id, runner_id, fleet_id, workspace_id, tenant_id, turn_id, turn_created_at, \
                  posture, provider, model, last_metered_at, fencing_token, run_expires_at, \
                  status, created_at, updated_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, now(), 'platform', 'anthropic', 'claude-sonnet-4-6', \
                         now(), $7, now() + interval '120 seconds', 'active', now(), now())",
            )
            .bind(rid)
            .bind(&registered.runner_id)
            .bind(&fleet)
            .bind(&workspace)
            .bind(&tenant)
            .bind(&turn_id)
            .bind(fence)
            .execute(&mut *conn)
            .await
            .expect("seed run");
        }
    }

    let exchanger = Arc::new(CountingExchanger::default());
    let bus = harness::bus().await;
    let run_service = RunService {
        runs: Runs::new(database.clone(), bus.clone(), Entropy::new()),
        durable_task_reports: None,
        turn_checkpoints: afd_fleet::run::turn_checkpoint::TurnCheckpoints::new(
            afd_fleet::durable_task::storage::CheckpointKeys::new(
                database.clone(),
                afd_vault::Vault::new(database.clone(), Arc::clone(&kek), Entropy::new()),
                af_wire::durable_task::CheckpointCipher::default(),
            ),
        ),
        accounts: afd_billing::Accounts::new(database.clone()),
        biller: Arc::new(afd_billing::ledger::LedgerBiller::new(database.clone())),
        memories: afd_memory::Memories::new(database.clone(), Entropy::new()),
        providers: afd_credential::provider::Providers::new(
            database.clone(),
            Arc::clone(&kek),
            Entropy::new(),
        ),
        vault: afd_vault::Vault::new(database.clone(), Arc::clone(&kek), Entropy::new()),
        broker: Arc::new(Broker::new(
            Arc::new(Registry::default()),
            Arc::clone(&exchanger) as Arc<dyn Exchanger>,
        )),
        grants: afd_approval::IntegrationGrants::new(database.clone(), Entropy::new()),
        thread: Arc::new(afd_fleet::run::history::Conversations::new(
            database.clone(),
        )),
    };

    let runner_token = registered.token.expose().to_owned();
    let router = Fleet::new()
        .with_runner(&runner_token, &registered.runner_id, Liveness::Live)
        .with_live_run_service(run_service)
        .router();

    // 1. Superseded run (fence 1) when thread holds fence 2 -> HTTP 409 UZ-RUN-005 ("superseded")
    // with ZERO upstream provider calls.
    for (label, rid, fence) in [
        ("superseded run with fence 1", &run_stale, 1u64),
        ("current run with stale fence 1", &run_current, 1u64),
    ] {
        let body = json!({
            "run_id": rid.as_str(),
            "fencing_token": fence,
            "integration": "github",
            "scope": null,
        })
        .to_string();
        let response = send(
            &router,
            Method::POST,
            "/v1/runners/me/credentials/mint",
            Some(&runner_token),
            &body,
        )
        .await;
        assert_eq!(response.status(), StatusCode::CONFLICT, "{label}");
        let doc = json_body(response).await;
        assert_eq!(
            doc.get("error_code"),
            Some(&json!(error_code::RUN_STALE_FENCING_TOKEN.as_str())),
            "{label}: expected RUN_STALE_FENCING_TOKEN (UZ-RUN-005)"
        );
        assert_eq!(
            doc.get("current_state"),
            Some(&json!("superseded")),
            "{label}: expected current_state = superseded"
        );
        assert_eq!(
            exchanger.calls.load(Ordering::SeqCst),
            0,
            "{label}: stale fence must make zero upstream provider calls"
        );
    }

    // 2. Current run with matching fence 2 -> HTTP 200 OK and provider called once.
    let valid_body = json!({
        "run_id": run_current.as_str(),
        "fencing_token": 2u64,
        "integration": "github",
        "scope": null,
    })
    .to_string();
    let ok = send(
        &router,
        Method::POST,
        "/v1/runners/me/credentials/mint",
        Some(&runner_token),
        &valid_body,
    )
    .await;
    assert_eq!(ok.status(), StatusCode::OK);
    assert_eq!(exchanger.calls.load(Ordering::SeqCst), 1);

    cleanup.finish().await.expect("cleanup rows");
    database.close().await;
    lane.cleanup().await;
}
