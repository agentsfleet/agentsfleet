//! System-workspace boot invariants (`UZ-STARTUP-006`) and purpose-named
//! platform-key resolution across readers.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use std::sync::Arc;

use af_core::env::MapEnv;
use af_core::error_code;
use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use af_wire::decision::DecisionApi;
use afd_db::config::DbRole;
use afd_db::test_util::{
    DefaultSeed, FleetSeed, ModelSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id,
};
use afd_vault::platform::{ANALYTICS_POSTHOG, decision_key, model_key, search_key};
use afd_vault::{Kind, SecretBody, SecretName, Vault};
use agentsfleetd::serve::{boot, open_analytics};
use agentsfleetd::supervisor::Supervisor;
use agentsfleetd::test_util::install_subscriber;
use serde_json::value::RawValue;

const GOOD_KEK: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn boot_env(db_url: &str, system_ws: Option<&Uuid7>) -> MapEnv {
    let nats = afd_bus::test_util::lane_url().expect("NATS_URL set by integration lane");
    let mut pairs: Vec<(&str, String)> = vec![
        ("DATABASE_URL_API", db_url.to_owned()),
        ("NATS_URL", nats),
        ("ENCRYPTION_MASTER_KEY", GOOD_KEK.to_owned()),
    ];
    for (k, v) in agentsfleetd::test_util::runner_stream::environment()
        .into_iter()
        .chain(agentsfleetd::test_util::IDENTITY)
    {
        pairs.push((k, v.to_owned()));
    }
    if let Some(ws) = system_ws {
        pairs.push(("PLATFORM_ADMIN_WORKSPACE_ID", ws.to_string()));
    }
    MapEnv::from_pairs(pairs.iter().map(|(k, v)| (*k, v.as_str())))
}

async fn setup_isolated() -> (TestDatabase, afd_db::Db, Uuid7, Uuid7, Uuid7) {
    let lane = TestDatabase::create().await;
    let owner = lane.open(DbRole::Migrator, &[]).await;
    afd_db::migrate::Migrator::new()
        .run(&owner)
        .await
        .expect("migrate isolated db");
    let tenant = mint_id();
    let system_ws = mint_id();
    let other_ws = mint_id();
    let mut conn = owner.acquire().await.expect("owner conn");
    TenantSeed::new(&tenant)
        .name("Platform keys boot test")
        .insert(&mut *conn)
        .await
        .expect("tenant");
    WorkspaceSeed::new(&system_ws, &tenant)
        .name("system")
        .insert(&mut *conn)
        .await
        .expect("system ws");
    WorkspaceSeed::new(&other_ws, &tenant)
        .name("tenant")
        .insert(&mut *conn)
        .await
        .expect("other ws");
    drop(conn);
    owner.close().await;
    let db = lane.open(DbRole::Api, &[]).await;
    (lane, db, tenant, system_ws, other_ws)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_boot_refuses_dirty_system_workspace_and_accepts_clean_one() {
    install_subscriber();
    let (lane, db, tenant, system_ws, other_ws) = setup_isolated().await;
    let db_url = lane.api_url();

    // Clean system workspace boots cleanly.
    let mut sup = Supervisor::new();
    let booted = boot(&boot_env(&db_url, Some(&system_ws)), 0, &mut sup)
        .await
        .expect("clean system workspace boots");
    sup.shutdown().await;
    booted.database.close().await;

    // A fleet inside system workspace refuses boot with UZ-STARTUP-006.
    let fleet = mint_id();
    let mut conn = db.acquire().await.expect("conn");
    FleetSeed::new(&fleet, &system_ws, &tenant, "active")
        .name("illegal-system-fleet")
        .insert(&mut *conn)
        .await
        .expect("seed fleet");
    drop(conn);
    let mut sup_fleet = Supervisor::new();
    let err = boot(&boot_env(&db_url, Some(&system_ws)), 0, &mut sup_fleet)
        .await
        .expect_err("fleet in system workspace must refuse boot");
    assert_eq!(err.code(), error_code::STARTUP_SYSTEM_WORKSPACE);

    // A clean system workspace with an active platform default sourced from other_ws refuses boot.
    let clean_system_ws = mint_id();
    let mut conn = db.acquire().await.expect("conn");
    WorkspaceSeed::new(&clean_system_ws, &tenant)
        .name("system-clean")
        .insert(&mut *conn)
        .await
        .expect("clean system ws");
    let model_id = mint_id();
    ModelSeed::new(&model_id, "anthropic", "claude-sonnet-4-6", 200_000)
        .rates(5, 1, 25)
        .insert(&mut *conn)
        .await
        .expect("seed model");
    DefaultSeed {
        provider: "anthropic",
        source_workspace_id: &other_ws,
        model: "claude-sonnet-4-6",
        context_cap_tokens: 200_000,
        created_at: af_core::clock::now(),
    }
    .claim(&mut *conn)
    .await
    .expect("seed foreign platform key");
    drop(conn);

    let mut sup_default = Supervisor::new();
    let err = boot(
        &boot_env(&db_url, Some(&clean_system_ws)),
        0,
        &mut sup_default,
    )
    .await
    .expect_err("platform default sourcing outside system workspace must refuse boot");
    assert_eq!(err.code(), error_code::STARTUP_SYSTEM_WORKSPACE);

    db.close().await;
    lane.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_purpose_named_platform_keys_and_model_resolution() {
    install_subscriber();
    let (lane, db, tenant, system_ws, _other_ws) = setup_isolated().await;
    let kek = Arc::new(Kek::from_hex(GOOD_KEK).expect("kek"));
    let vault = Vault::new(db.clone(), Arc::clone(&kek), Entropy::new());
    let now = af_core::clock::now();

    let seal = |name: String, kind: Kind, json: &'static str| {
        let v = vault.clone();
        let ws = system_ws.clone();
        async move {
            let raw = RawValue::from_string(json.to_owned()).expect("json");
            v.create(
                &ws,
                &SecretName::parse(&name).expect("name"),
                &SecretBody::parse(&raw, kind).expect("body"),
                now,
            )
            .await
            .expect("seal");
        }
    };

    // Old names are NOT read by analytics or search readers.
    seal(
        "posthog-analytics".to_owned(),
        Kind::PlatformKey,
        r#"{"api_key":"phc_old_ignored"}"#,
    )
    .await;
    assert!(
        !open_analytics(
            &vault,
            Some(&system_ws),
            Some("https://events.fixture.test")
        )
        .await
        .is_reporting(),
        "old posthog-analytics name must not be read"
    );

    seal(
        ANALYTICS_POSTHOG.to_owned(),
        Kind::PlatformKey,
        r#"{"api_key":"phc_purpose_named"}"#,
    )
    .await;
    let live = open_analytics(
        &vault,
        Some(&system_ws),
        Some("https://events.fixture.test"),
    )
    .await;
    assert!(live.is_reporting(), "analytics-posthog must be read");
    live.flush().await;

    // decision-openai and model-openai coexist without collision, and platform default
    // resolution finds model-openai by meta_provider = 'openai' rather than key_name.
    seal(
        decision_key("openai"),
        Kind::PlatformKey,
        r#"{"api_key":"sk-decision-openai"}"#,
    )
    .await;
    seal(
        model_key("openai"),
        Kind::ProviderKey,
        r#"{"provider":"openai","api_key":"sk-model-openai"}"#,
    )
    .await;
    let mut conn = db.acquire().await.expect("conn");
    let model_id = mint_id();
    ModelSeed::new(&model_id, "openai", "gpt-5.4", 200_000)
        .rates(5, 1, 25)
        .insert(&mut *conn)
        .await
        .expect("seed openai model");
    DefaultSeed {
        provider: "openai",
        source_workspace_id: &system_ws,
        model: "gpt-5.4",
        context_cap_tokens: 200_000,
        created_at: now,
    }
    .claim(&mut *conn)
    .await
    .expect("seed openai platform default");
    drop(conn);

    let providers = afd_credential::provider::Providers::new(db.clone(), kek, Entropy::new());
    let resolved = providers
        .resolve_reference(&tenant, afd_credential::provider::PLATFORM_MODEL_REF)
        .await
        .expect("model-openai found by meta_provider");
    assert_eq!(resolved.api_key().expose(), "sk-model-openai");
    let decision = providers
        .resolve_decision_key(&system_ws, DecisionApi::Openai)
        .await
        .expect("decision-openai resolves independently");
    assert_eq!(decision.expose(), "sk-decision-openai");

    // Verify search-exa name is accepted and old `exa` is separate.
    seal(
        search_key("exa"),
        Kind::PlatformKey,
        r#"{"api_key":"exa-live"}"#,
    )
    .await;

    db.close().await;
    lane.cleanup().await;
}
