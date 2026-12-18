//! Proves `loops.runs` issuance, reassignment, metering, stale fences, and upload scoping.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use crate::rows::{LAPSE, Row};
use crate::seed::{self, MODEL, POSTURE, PROVIDER, Seeded, seeded};
use crate::support::Fixtures;
use afd_fleet::run::{Billed, Delivery, Kind, Refused};

fn billed(tenant_id: &af_core::id::Uuid7) -> Billed<'_> {
    Billed {
        tenant_id,
        posture: POSTURE,
        provider: PROVIDER,
        model: MODEL,
    }
}

#[tokio::test]
async fn test_a_lapsed_run_is_reassigned_not_re_pulled() {
    let fixtures = Fixtures::create().await;
    let Seeded {
        runners: [first, second],
        fleet,
        tenant,
        ..
    } = seeded::<2>(&fixtures).await;
    let (runs, now) = (fixtures.runs(), fixtures.enrolled_at());

    let held = seed::select_fleet(&runs, &first, &fleet)
        .await
        .expect("the fleet is leasable");
    assert_eq!(held.opened.received.delivery, Delivery::First);

    let issued = runs
        .issue(&first, &held, billed(&tenant), now)
        .await
        .expect("the run row must be written")
        .expect("the assignment is still held");
    assert_eq!(
        fixtures.text(Row::Run(&issued.run_id), "status").await,
        Some("active".to_owned()),
    );

    fixtures
        .age(Row::Thread(&fleet), "run_expires_at", LAPSE)
        .await;
    let reassigned = seed::select_fleet(&runs, &second, &fleet)
        .await
        .expect("a lapsed assignment is winnable");
    assert_eq!(reassigned.kind, Kind::Reassigned);
    assert_eq!(reassigned.turn_id, held.turn_id);
    assert!(reassigned.fence > held.fence);
    assert_eq!(
        fixtures.text(Row::Run(&issued.run_id), "status").await,
        Some("expired".to_owned()),
    );
    fixtures.cleanup().await;
}

#[tokio::test]
async fn test_every_run_meters_from_its_own_issue() {
    let fixtures = Fixtures::create().await;
    let Seeded {
        runners: [first, second],
        fleet,
        tenant,
        ..
    } = seeded::<2>(&fixtures).await;
    let runs = fixtures.runs();

    let held = seed::select_fleet(&runs, &first, &fleet)
        .await
        .expect("the fleet is leasable");
    runs.issue(&first, &held, billed(&tenant), fixtures.enrolled_at())
        .await
        .expect("fresh run")
        .expect("still held");
    let dead_holders_cursor = fixtures.metered_since(&fleet).await;

    fixtures
        .age(Row::Thread(&fleet), "run_expires_at", LAPSE)
        .await;
    let reassigned = seed::select_fleet(&runs, &second, &fleet)
        .await
        .expect("lapsed assignment");
    assert_eq!(reassigned.kind, Kind::Reassigned);
    runs.issue(
        &second,
        &reassigned,
        billed(&tenant),
        fixtures.enrolled_at(),
    )
    .await
    .expect("reassigned run")
    .expect("still held");
    assert!(fixtures.metered_since(&fleet).await > dead_holders_cursor);
    fixtures.cleanup().await;
}

#[tokio::test]
async fn test_a_stale_assignment_writes_no_run() {
    let fixtures = Fixtures::create().await;
    let Seeded {
        runners: [first, second],
        fleet,
        tenant,
        ..
    } = seeded::<2>(&fixtures).await;
    let (runs, now) = (fixtures.runs(), fixtures.enrolled_at());
    let held = seed::select_fleet(&runs, &first, &fleet)
        .await
        .expect("leasable");
    fixtures
        .age(Row::Thread(&fleet), "run_expires_at", LAPSE)
        .await;

    let expired = runs
        .issue(&first, &held, billed(&tenant), fixtures.enrolled_at())
        .await
        .expect("fenced insert");
    assert!(matches!(expired, Err(Refused::Fenced(_))));

    assert!(
        runs.assign(&held.fleet_id, &second, afd_runner::timing::RUN_TTL)
            .await
            .expect("assign")
            .is_some()
    );
    let superseded = runs
        .issue(&first, &held, billed(&tenant), now)
        .await
        .expect("fenced insert");
    assert!(matches!(superseded, Err(Refused::Fenced(_))));
    let mut conn = fixtures.database.acquire().await.expect("database");
    let active: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM loops.runs WHERE fleet_id = $1 AND status = 'active'",
    )
    .bind(&fleet)
    .fetch_one(&mut *conn)
    .await
    .expect("active runs");
    assert_eq!(active, 0);
    drop(conn);
    fixtures.cleanup().await;
}

async fn seed_provider_secret(
    fixtures: &Fixtures,
    workspace: &af_core::id::Uuid7,
    kek: &af_crypto::secret::Kek,
) {
    use af_crypto::{aad::Aad, envelope::Sealer};
    use afd_db::test_util::mint_id;
    let body = format!(r#"{{"provider":"{PROVIDER}","api_key":"sk-fixture-not-a-credential"}}"#);
    let sealed = Sealer::new()
        .seal(
            kek,
            &Aad::new(workspace.as_str(), PROVIDER),
            body.as_bytes(),
        )
        .expect("seal");
    let mut conn = fixtures.database.acquire().await.expect("db");
    sqlx::query(
        "INSERT INTO vault.secrets (id, workspace_id, key_name, kek_version, dek_ciphertext, \
         dek_nonce, dek_tag, secret_nonce, secret_ciphertext, secret_tag, created_at, updated_at, \
         meta_kind, meta_provider, meta_has_key) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,now(),now(),'provider_key',$3,TRUE) \
         ON CONFLICT (workspace_id, key_name) DO NOTHING",
    )
    .bind(mint_id())
    .bind(workspace)
    .bind(PROVIDER)
    .bind(sealed.kek_version())
    .bind(sealed.wrapped_dek())
    .bind(sealed.dek_nonce().as_slice())
    .bind(sealed.dek_tag().as_slice())
    .bind(sealed.payload_nonce().as_slice())
    .bind(sealed.payload_ciphertext())
    .bind(sealed.payload_tag().as_slice())
    .execute(&mut *conn)
    .await
    .expect("provider key");
}

async fn seed_upload_scope_rows(
    fixtures: &Fixtures,
    workspace: &af_core::id::Uuid7,
    tenant: &af_core::id::Uuid7,
    fleet: &af_core::id::Uuid7,
    kek: &af_crypto::secret::Kek,
) -> (af_core::id::Uuid7, af_core::id::Uuid7) {
    use afd_db::test_util::{FleetSeed, mint_id};
    let (other_fleet, own_upload, foreign_upload) = (mint_id(), mint_id(), mint_id());
    let mut conn = fixtures.database.acquire().await.expect("db");
    FleetSeed::new(&other_fleet, workspace, tenant, "active")
        .insert(&mut *conn)
        .await
        .expect("f");
    for (id, target, name) in [
        (&own_upload, fleet, "own.pdf"),
        (&foreign_upload, &other_fleet, "x.pdf"),
    ] {
        sqlx::query(
            "INSERT INTO fleet.uploads (id, workspace_id, fleet_id, name, media_type, size_bytes, \
             sha256, bucket_reference, stored_at, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, 'application/pdf', 12, $5, 'ref', now(), now(), now())",
        )
        .bind(id)
        .bind(workspace)
        .bind(target)
        .bind(name)
        .bind("ab".repeat(32))
        .execute(&mut *conn)
        .await
        .expect("insert upload");
    }
    drop(conn);
    seed_provider_secret(fixtures, workspace, kek).await;
    (own_upload, foreign_upload)
}

async fn seed_upload_store(
    fixtures: &Fixtures,
    workspace: &af_core::id::Uuid7,
    kek: std::sync::Arc<af_crypto::secret::Kek>,
) -> afd_fleet::durable_task::storage::R2CheckpointStore {
    use af_crypto::entropy::Entropy;
    use afd_fleet::durable_task::storage::{
        CheckpointKeys, CheckpointStorageConfig, R2CheckpointStore,
    };
    use afd_vault::{SecretBody, SecretName, Vault};
    use serde_json::value::RawValue;
    let vault = Vault::new(fixtures.database.clone(), kek, Entropy::new());
    let r2 = RawValue::from_string(r#"{"access_key_id":"k","secret_access_key":"s"}"#.to_owned())
        .expect("raw");
    vault
        .create(
            workspace,
            &SecretName::parse("run-issue-r2").expect("n"),
            &SecretBody::parse(&r2).expect("b"),
            fixtures.enrolled_at(),
        )
        .await
        .expect("r2 secret");
    let cfg = garde::Unvalidated::new(CheckpointStorageConfig {
        endpoint: "https://r2.example.test".to_owned(),
        bucket: "uploads-scope".to_owned(),
        credential_name: "run-issue-r2".to_owned(),
    })
    .validate()
    .expect("cfg");
    R2CheckpointStore::new(
        cfg,
        workspace.clone(),
        CheckpointKeys::new(
            fixtures.database.clone(),
            vault,
            af_wire::durable_task::CheckpointCipher::default(),
        ),
        afd_identity::direct(std::time::Duration::from_secs(5))
            .build()
            .expect("http"),
    )
}

fn assert_single_own_upload(body: &serde_json::Value, own_upload: &af_core::id::Uuid7) {
    let uploads = body
        .get("uploads")
        .and_then(serde_json::Value::as_array)
        .expect("uploads array");
    assert_eq!(
        uploads.len(),
        1,
        "foreign fleet upload must be excluded: {uploads:?}"
    );
    let own = uploads.first().expect("own upload");
    assert_eq!(
        own.get("id").and_then(serde_json::Value::as_str),
        Some(own_upload.as_str())
    );
    assert_eq!(
        own.get("name").and_then(serde_json::Value::as_str),
        Some("own.pdf")
    );
    assert!(
        own.get("url")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|u| u.starts_with("https://r2.example.test/")),
        "{own:?}"
    );
}

/// A run issues signed links ONLY for stored uploads belonging to its own fleet.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_run_is_given_links_for_its_own_fleets_uploads_alone() {
    use af_crypto::secret::Kek;
    use af_wire::turn::TurnKind;
    use afd_db::test_util::{DefaultSeed, PlatformDefault};
    use std::sync::Arc;
    let fixtures = Fixtures::create().await;
    let (fleet, workspace, tenant, [runner]) = seed::seeded_parts::<1>(&fixtures).await;
    let kek = Arc::new(Kek::from_hex(crate::report_seed::FIXTURE_KEK_HEX).expect("kek"));
    let (own_upload, foreign_upload) =
        seed_upload_scope_rows(&fixtures, &workspace, &tenant, &fleet, &kek).await;
    fixtures
        .seed_wallet(&tenant, crate::report_seed::DEEP_POOL)
        .await;
    fixtures.seed_model_rate(PROVIDER, MODEL).await;
    let store = seed_upload_store(&fixtures, &workspace, kek).await;
    let _default = PlatformDefault::hold(
        &fixtures.database,
        DefaultSeed {
            provider: PROVIDER,
            source_workspace_id: &workspace,
            model: MODEL,
            context_cap_tokens: 128_000,
            created_at: fixtures.enrolled_at(),
        },
    )
    .await;
    let req = serde_json::json!({"message":"check","uploads":[own_upload.as_str(), foreign_upload.as_str()]}).to_string();
    crate::queue::enqueue(
        &fixtures.database,
        &fleet,
        &workspace,
        seed::ACTOR,
        TurnKind::Chat.as_str(),
        &req,
        fixtures.enrolled_at(),
    )
    .await;
    let held = seed::select_fleet(&fixtures.runs(), &runner, &fleet)
        .await
        .expect("held");
    let mut plane = fixtures.plane();
    plane.turn_checkpoints = plane.turn_checkpoints.with_storage(Some(store));
    let body = plane
        .assign_selected(held, &runner, fixtures.enrolled_at())
        .await
        .expect("assign")
        .expect("run");
    assert_single_own_upload(&body, &own_upload);
    fixtures.cleanup().await;
}
