//! Lock-free single-statement MVCC cost and error-parity proofs for
//! `Providers::resolve_reference` and `Providers::resolve_observed`.

use af_core::error_code;
use af_core::test_util::trace::Capture;
use afd_billing::Posture;
use afd_credential::provider::{Added, KeyRef, PLATFORM_MODEL_REF};
use afd_db::Db;
use afd_db::test_util::mint_id;
use afd_db::test_util::statements::{Window, transactions_begun};

use super::{CAP, Lane, MODEL, MODEL_KEY_NAME, NOW, PROVIDER};

/// Counts every transaction-control round trip (`BEGIN`, `SAVEPOINT`, `RELEASE`,
/// `COMMIT`, `ROLLBACK`) executed by non-observer roles in this database.
const READ_TX_CONTROL: &str = "SELECT COALESCE(sum(calls), 0)::bigint FROM pg_stat_statements \
       WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
         AND toplevel \
         AND query ~* '^\\s*(BEGIN|START TRANSACTION|COMMIT|END|ROLLBACK|SAVEPOINT|RELEASE|ABORT)\\y' \
         AND userid <> (SELECT oid FROM pg_roles WHERE rolname = current_user)";

async fn tx_control_calls(owner: &Db) -> u64 {
    let mut connection = owner
        .acquire()
        .await
        .expect("the counter must reach its database");
    let calls: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(READ_TX_CONTROL))
        .persistent(false)
        .fetch_one(&mut *connection)
        .await
        .expect("pg_stat_statements must answer");
    u64::try_from(calls).unwrap_or(0)
}

async fn seed_byok_entry(lane: &Lane) -> String {
    let Added::Stored(entry) = lane
        .providers
        .add_entry(
            &lane.tenant,
            MODEL,
            KeyRef {
                workspace_id: &lane.workspace,
                name: MODEL_KEY_NAME,
            },
            NOW,
        )
        .await
        .expect("an entry over a stored credential is an outcome")
    else {
        panic!("the credential is stored, so the entry stores");
    };
    entry.id.as_str().to_owned()
}

// Value: protects=BYOK provider resolution runs as one lock-free autocommit MVCC
// SELECT with zero transaction-control or FOR SHARE round trips; fails_when=
// resolve_read reintroduces BEGIN/SAVEPOINT/FOR SHARE or a second vault read;
// why_new=replaces the 8-RT locking resolve path; seam=pg_stat_statements +
// per-pool Db::acquires(); no_claim=registered::read lock order (covered by
// resolution_locks).
#[tokio::test]
async fn byok_resolve_reference_executes_one_lock_free_statement() {
    let lane = Lane::create().await;
    lane.key("sk-byok-single-rt", false).await;
    let reference = seed_byok_entry(&lane).await;

    let acquires_before = lane.api.acquires();
    let tx_before = transactions_begun(&lane.owner).await;
    let tx_ctl_before = tx_control_calls(&lane.owner).await;
    let window = Window::open(&lane.owner).await;

    let resolved = lane
        .providers
        .resolve_reference(&lane.tenant, &reference)
        .await
        .expect("BYOK reference resolves");

    let ran = window.close().await;
    let acquires = lane.api.acquires() - acquires_before;
    let tx_begun = transactions_begun(&lane.owner).await - tx_before;
    let tx_ctl = tx_control_calls(&lane.owner).await - tx_ctl_before;

    assert_eq!(resolved.posture, Posture::SelfManaged);
    assert_eq!(&*resolved.provider, PROVIDER);
    assert_eq!(&*resolved.model, MODEL);
    assert_eq!(
        resolved.context_cap_tokens,
        u32::try_from(CAP).expect("cap")
    );
    assert_eq!(resolved.api_key().expose(), "sk-byok-single-rt");
    assert_eq!(
        acquires, 1,
        "BYOK resolution must use 1 pool acquire, got {acquires}"
    );
    assert_eq!(
        tx_begun,
        0,
        "BYOK resolution must open 0 transactions, got {tx_begun} (tx_ctl={tx_ctl}, stmts={:?})",
        ran.statements()
    );
    assert_eq!(
        tx_ctl,
        0,
        "BYOK resolution must emit 0 transaction-control statements, got {tx_ctl} (stmts={:?})",
        ran.statements()
    );
    assert_eq!(
        ran.total(),
        1,
        "BYOK resolution must run exactly 1 SQL statement, got {}: {:?}",
        ran.total(),
        ran.statements()
    );
    assert_eq!(
        ran.calls_containing("FOR SHARE"),
        0,
        "BYOK resolution must take no FOR SHARE locks: {:?}",
        ran.statements()
    );
    assert_eq!(
        ran.calls_containing("FOR UPDATE"),
        0,
        "BYOK resolution must take no FOR UPDATE locks: {:?}",
        ran.statements()
    );

    lane.cleanup().await;
}

// Value: protects=cold platform-key cache miss runs one lock-free autocommit
// statement and warms the cache so the subsequent lookup costs 0 SQL and 0
// pool acquires; fails_when=resolve_platform regresses to multi-RT locking or
// drops cache witnesses; why_new=replaces the 8-RT locking platform miss path;
// seam=pg_stat_statements + per-pool Db::acquires(); no_claim=TTL/price-window
// eviction (covered by window.rs).
#[tokio::test]
async fn platform_cold_miss_executes_one_lock_free_statement_and_warms_cache() {
    let lane = Lane::create().await;
    lane.key("sk-platform-single-rt", false).await;
    lane.activate_default().await;
    let observed = lane.observed().await;

    let acquires_before = lane.api.acquires();
    let tx_before = transactions_begun(&lane.owner).await;
    let tx_ctl_before = tx_control_calls(&lane.owner).await;
    let window = Window::open(&lane.owner).await;

    let cold = lane
        .providers
        .resolve_observed(&lane.tenant, PLATFORM_MODEL_REF, Some(&observed.key))
        .await
        .expect("platform default resolves on cold cache miss");

    let ran = window.close().await;
    let acquires = lane.api.acquires() - acquires_before;
    let tx_begun = transactions_begun(&lane.owner).await - tx_before;
    let tx_ctl = tx_control_calls(&lane.owner).await - tx_ctl_before;

    assert_eq!(cold.posture, Posture::Platform);
    assert_eq!(&*cold.provider, PROVIDER);
    assert_eq!(&*cold.model, MODEL);
    assert_eq!(cold.context_cap_tokens, u32::try_from(CAP).expect("cap"));
    assert_eq!(cold.api_key().expose(), "sk-platform-single-rt");
    assert_eq!(acquires, 1, "cold platform miss must use 1 pool acquire");
    assert_eq!(
        tx_begun,
        0,
        "cold platform miss must open 0 transactions (tx_ctl={tx_ctl}, stmts={:?})",
        ran.statements()
    );
    assert_eq!(
        tx_ctl,
        0,
        "cold platform miss must emit 0 transaction-control statements (stmts={:?})",
        ran.statements()
    );
    assert_eq!(
        ran.total(),
        1,
        "cold platform miss must run exactly 1 SQL statement: {:?}",
        ran.statements()
    );
    assert_eq!(
        ran.calls_containing("FOR SHARE"),
        0,
        "cold platform miss must take no FOR SHARE locks: {:?}",
        ran.statements()
    );

    let hit_acquires_before = lane.api.acquires();
    let hit_tx_ctl_before = tx_control_calls(&lane.owner).await;
    let hit_window = Window::open(&lane.owner).await;

    let warm = lane
        .providers
        .resolve_observed(&lane.tenant, PLATFORM_MODEL_REF, Some(&observed.key))
        .await
        .expect("platform default resolves from cache");

    let hit_ran = hit_window.close().await;
    let hit_acquires = lane.api.acquires() - hit_acquires_before;
    let hit_tx_ctl = tx_control_calls(&lane.owner).await - hit_tx_ctl_before;

    assert_eq!(warm.api_key().expose(), "sk-platform-single-rt");
    assert_eq!(hit_acquires, 0, "cache hit must acquire 0 connections");
    assert_eq!(hit_tx_ctl, 0, "cache hit must emit 0 tx-control statements");
    assert_eq!(
        hit_ran.total(),
        0,
        "cache hit must run 0 SQL statements: {:?}",
        hit_ran.statements()
    );

    lane.cleanup().await;
}

fn assert_secret_missing(err: &afd_credential::Error, context: &str) {
    assert_eq!(
        err.code(),
        error_code::INTERNAL_OPERATION_FAILED,
        "{context}"
    );
    assert!(!err.is_retryable(), "{context}");
    assert!(
        err.to_string().contains("vault row that is not held"),
        "{context}: expected ProviderSecretMissing, got {err}"
    );
}

async fn assert_missing_reference_paths(lane: &Lane) {
    // 1. Invalid non-UUID reference short-circuits with 0 DB acquires and 0 SQL.
    let acquires_before = lane.api.acquires();
    let tx_ctl_before = tx_control_calls(&lane.owner).await;
    let window = Window::open(&lane.owner).await;
    let invalid = lane
        .providers
        .resolve_reference(&lane.tenant, "not-a-uuid")
        .await
        .expect_err("non-UUID reference must fail");
    let ran = window.close().await;
    assert_secret_missing(&invalid, "non-UUID reference");
    assert_eq!(lane.api.acquires() - acquires_before, 0);
    assert_eq!(tx_control_calls(&lane.owner).await - tx_ctl_before, 0);
    assert_eq!(ran.total(), 0, "{:?}", ran.statements());

    // 2. Unknown valid UUIDv7 reference runs 1 statement and returns ProviderSecretMissing.
    let missing_ref = mint_id();
    let acquires_before = lane.api.acquires();
    let window = Window::open(&lane.owner).await;
    let missing = lane
        .providers
        .resolve_reference(&lane.tenant, missing_ref.as_str())
        .await
        .expect_err("unknown UUID reference must fail");
    let ran = window.close().await;
    assert_secret_missing(&missing, "unknown UUID reference");
    assert_eq!(lane.api.acquires() - acquires_before, 1);
    assert_eq!(ran.total(), 1, "{:?}", ran.statements());
}

async fn assert_disallowed_kind_before_decrypt(lane: &Lane, reference: &str) {
    // 3. Disallowed meta_kind refuses with ProviderSecretMissing BEFORE decrypting
    //    (even when the ciphertext tag is corrupted).
    sqlx::query(
        "UPDATE vault.secrets \
            SET meta_kind = 'custom_secret', \
                secret_tag = decode(repeat('00', 16), 'hex') \
          WHERE workspace_id = $1 AND key_name = $2",
    )
    .bind(&lane.workspace)
    .bind(MODEL_KEY_NAME)
    .execute(&mut *lane.owner.acquire().await.expect("owner"))
    .await
    .expect("mutate meta_kind and corrupt tag");

    let wrong_kind = lane
        .providers
        .resolve_reference(&lane.tenant, reference)
        .await
        .expect_err("disallowed meta_kind must fail");
    assert_secret_missing(&wrong_kind, "disallowed meta_kind");
}

async fn assert_corrupt_allowed_kind_fails_aead(lane: &Lane, reference: &str) {
    // 5. Allowed meta_kind with corrupted tag propagates the Vault AEAD error.
    sqlx::query(
        "UPDATE vault.secrets SET meta_kind = 'provider_key' \
          WHERE workspace_id = $1 AND key_name = $2",
    )
    .bind(&lane.workspace)
    .bind(MODEL_KEY_NAME)
    .execute(&mut *lane.owner.acquire().await.expect("owner"))
    .await
    .expect("restore provider_key meta_kind");

    let aead = lane
        .providers
        .resolve_reference(&lane.tenant, reference)
        .await
        .expect_err("corrupted ciphertext under allowed kind must fail AEAD");
    assert_eq!(aead.code(), error_code::INTERNAL_OPERATION_FAILED);
    assert!(!aead.is_retryable());
    assert!(
        aead.to_string().contains("secrets vault would not answer"),
        "expected Vault AEAD failure, got {aead}"
    );
}

async fn assert_unroutable_paths(lane: &Lane, reference: &str) {
    // 6. Endpoint mismatch fails routing in `into_registration` with ProviderSecretMissing
    //    before attempting decryption.
    sqlx::query(
        "UPDATE vault.secrets SET meta_base_url = 'https://other.example.com/v1' \
          WHERE workspace_id = $1 AND key_name = $2",
    )
    .bind(&lane.workspace)
    .bind(MODEL_KEY_NAME)
    .execute(&mut *lane.owner.acquire().await.expect("owner"))
    .await
    .expect("pin mismatched endpoint");

    let mismatched_endpoint = lane
        .providers
        .resolve_reference(&lane.tenant, reference)
        .await
        .expect_err("endpoint outside model route must not resolve");
    assert_secret_missing(&mismatched_endpoint, "mismatched endpoint");

    // 7. Unroutable model (inference = NULL) returns ProviderSecretMissing before decrypting.
    sqlx::query(
        "UPDATE model.platform_models SET inference = NULL WHERE provider = $1 AND model_name = $2",
    )
    .bind(PROVIDER)
    .bind(MODEL)
    .execute(&mut *lane.owner.acquire().await.expect("owner"))
    .await
    .expect("clear model inference");

    let unroutable = lane
        .providers
        .resolve_reference(&lane.tenant, reference)
        .await
        .expect_err("model without saved inference must not route");
    assert_secret_missing(&unroutable, "unroutable model");
}

// Value: protects=exact error, short-circuit, kind-allowlist, and unplaceable
// warning parity on the lock-free resolution path; fails_when=invalid refs hit
// Postgres, disallowed kinds decrypt ciphertext, unplaceable meta_kind skips
// its warning, or missing/unroutable/corrupt rows misclassify; why_new=new
// single-query resolve_read path; seam=pg_stat_statements + tracing Capture;
// no_claim=HTTP status mapping.
#[tokio::test]
async fn resolve_reference_preserves_error_and_logging_parity() {
    af_core::test_util::trace::install_subscriber();
    let lane = Lane::create().await;
    lane.key("sk-parity", false).await;
    let reference = seed_byok_entry(&lane).await;

    assert_missing_reference_paths(&lane).await;
    assert_disallowed_kind_before_decrypt(&lane, &reference).await;

    // 4. Unplaceable/unknown meta_kind logs `secret_unplaceable_refused` and
    //    returns ProviderSecretMissing without decrypting.
    sqlx::query(
        "UPDATE vault.secrets SET meta_kind = 'future_unknown_kind' \
          WHERE workspace_id = $1 AND key_name = $2",
    )
    .bind(&lane.workspace)
    .bind(MODEL_KEY_NAME)
    .execute(&mut *lane.owner.acquire().await.expect("owner"))
    .await
    .expect("mutate meta_kind to unknown");

    let unplaceable = {
        let capture = Capture::install();
        let err = lane
            .providers
            .resolve_reference(&lane.tenant, &reference)
            .await
            .expect_err("unplaceable meta_kind must fail");
        let logged = capture.only("secret_unplaceable_refused");
        assert_eq!(
            logged.field("error_code"),
            Some(error_code::VAULT_DATA_INVALID.as_str())
        );
        assert_eq!(logged.field("name"), Some(MODEL_KEY_NAME));
        assert_eq!(logged.field("stored"), Some("future_unknown_kind"));
        err
    };
    assert_secret_missing(&unplaceable, "unplaceable meta_kind");

    assert_corrupt_allowed_kind_fails_aead(&lane, &reference).await;
    assert_unroutable_paths(&lane, &reference).await;

    lane.cleanup().await;
}
