//! Postgres-backed self-hosted API keys (`identity.api_keys`) over live
//! Postgres (`api_runtime` role).
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::error_code;
use af_core::paging::Page;
use af_crypto::entropy::Entropy;
use afd_auth::api_key::{ApiKeyVerifier as _, ApiKeyVerifyError};
use afd_auth::credential::Presented;
use afd_auth::principal::Subject;
use afd_db::config::DbRole;
use afd_db::test_util::{TestDatabase, mint_id};
use afd_tenant::apikey::{ApiKeySort, KeyId, KeyName, MintRequest, PostgresApiKeys};
use afd_tenant::signup::{NewAccount, Signups, personal_tenant_name};
use jiff::Timestamp;

const SEED: Timestamp = Timestamp::constant(1_760_000_000, 0);

fn fresh_subject() -> Subject {
    let raw = format!("rauthy_{}", mint_id().to_string().replace('-', ""));
    Subject::new(&raw).expect("valid subject")
}

#[tokio::test]
async fn postgres_api_keys_full_lifecycle_and_capabilities() {
    let lane = TestDatabase::shared();
    let db = lane.open(DbRole::Api, &[]).await;
    let entropy = Entropy::new();
    let signups = Signups::new(db.clone(), entropy.clone());
    let keys = PostgresApiKeys::new(db, entropy);

    let subject = fresh_subject();
    let email = format!("{}@selfhost.test", subject.as_str());
    let tenant_name = personal_tenant_name(&email).expect("valid email");
    signups
        .bootstrap(
            NewAccount {
                oidc_subject: subject.as_str(),
                email: &email,
                display_name: Some("Self Host"),
            },
            tenant_name,
            SEED,
        )
        .await
        .expect("bootstrap user");

    let minted = keys
        .mint(
            &MintRequest {
                subject: &subject,
                name: KeyName::parse("ci-runner").expect("valid name"),
            },
            SEED,
        )
        .await
        .expect("mint key");
    assert!(minted.credential.expose().starts_with("ak_"));

    // Active duplicate name is refused with APIKEY_NAME_TAKEN.
    let dup = keys
        .mint(
            &MintRequest {
                subject: &subject,
                name: KeyName::parse("ci-runner").expect("valid name"),
            },
            SEED,
        )
        .await
        .expect_err("duplicate active name refused");
    assert_eq!(dup.code(), error_code::APIKEY_NAME_TAKEN);

    // Presented key verifies cleanly and identifies the subject + key name.
    let presented = Presented::new(minted.credential.expose()).expect("valid presented");
    let verified = keys
        .verify_api_key(&presented)
        .await
        .expect("active key verifies");
    assert_eq!(verified.id.as_ref(), minted.id);
    assert_eq!(verified.subject, subject);
    assert_eq!(verified.name.as_ref(), "ci-runner");

    // Listing returns the minted key.
    let page = Page::<ApiKeySort> {
        limit: 10,
        sort: ApiKeySort::CreatedDescending,
        cursor: None,
    };
    let listed = keys.list(&subject, &page).await.expect("list keys");
    assert_eq!(listed.keys.len(), 1);
    let first = listed.keys.first().expect("listed key");
    assert_eq!(first.id, minted.id);
    assert!(first.revoked_at.is_none());

    // Deleting an active key is refused before revocation.
    let key_id = KeyId::parse(&minted.id).expect("valid key id");
    let del_active = keys
        .delete(&subject, key_id)
        .await
        .expect_err("active key cannot be deleted");
    assert_eq!(del_active.code(), error_code::APIKEY_MUST_REVOKE_FIRST);

    // Revoking immediately cuts off verification and allows name reuse.
    let revoked = keys.revoke(&subject, key_id).await.expect("revoke key");
    assert_eq!(revoked.id, minted.id);
    assert_eq!(
        keys.verify_api_key(&presented).await,
        Err(ApiKeyVerifyError::Revoked)
    );
    let re_revoke = keys
        .revoke(&subject, key_id)
        .await
        .expect_err("double revoke refused");
    assert_eq!(re_revoke.code(), error_code::APIKEY_ALREADY_REVOKED);

    // Deleting the revoked key removes it permanently.
    keys.delete(&subject, key_id)
        .await
        .expect("delete revoked key");
    assert_eq!(
        keys.verify_api_key(&presented).await,
        Err(ApiKeyVerifyError::Invalid)
    );
}

#[tokio::test]
async fn postgres_api_keys_negative_boundaries_and_name_reuse() {
    let lane = TestDatabase::shared();
    let db = lane.open(DbRole::Api, &[]).await;
    let entropy = Entropy::new();
    let signups = Signups::new(db.clone(), entropy.clone());
    let keys = PostgresApiKeys::new(db, entropy);

    let subject = fresh_subject();
    let unknown = fresh_subject();
    let email = format!("{}@selfhost.test", subject.as_str());
    let tenant_name = personal_tenant_name(&email).expect("valid email");
    signups
        .bootstrap(
            NewAccount {
                oidc_subject: subject.as_str(),
                email: &email,
                display_name: Some("Self Host"),
            },
            tenant_name,
            SEED,
        )
        .await
        .expect("bootstrap user");

    let first = keys
        .mint(
            &MintRequest {
                subject: &subject,
                name: KeyName::parse("ci-runner").expect("valid name"),
            },
            SEED,
        )
        .await
        .expect("mint first key");
    let first_id = KeyId::parse(&first.id).expect("valid key id");
    keys.revoke(&subject, first_id).await.expect("revoke first");

    // Partial unique index (WHERE revoked_at IS NULL) lets the revoked name be reused.
    let reused = keys
        .mint(
            &MintRequest {
                subject: &subject,
                name: KeyName::parse("ci-runner").expect("valid name"),
            },
            SEED,
        )
        .await
        .expect("name reuse succeeds after revoke");
    assert_ne!(reused.id, first.id);

    // Negative boundaries: unknown subject, malformed KeyId, and cross-subject isolation.
    let missing_sub = keys
        .mint(
            &MintRequest {
                subject: &unknown,
                name: KeyName::parse("orphan-key").expect("valid name"),
            },
            SEED,
        )
        .await
        .expect_err("unknown subject cannot mint");
    assert_eq!(missing_sub.code(), error_code::AUTH_FORBIDDEN);

    let non_uuid = KeyId::parse("not_a_uuid").expect("valid key id syntax");
    assert_eq!(
        keys.revoke(&subject, non_uuid)
            .await
            .expect_err("non-UUID revoke")
            .code(),
        error_code::APIKEY_NOT_FOUND
    );
    assert_eq!(
        keys.delete(&subject, non_uuid)
            .await
            .expect_err("non-UUID delete")
            .code(),
        error_code::APIKEY_NOT_FOUND
    );
    assert_eq!(
        keys.revoke(&unknown, KeyId::parse(&reused.id).expect("valid id"))
            .await
            .expect_err("cross-subject revoke")
            .code(),
        error_code::APIKEY_NOT_FOUND
    );
    assert_eq!(
        keys.delete(&unknown, first_id)
            .await
            .expect_err("cross-subject delete")
            .code(),
        error_code::APIKEY_NOT_FOUND
    );
}

#[tokio::test]
async fn postgres_api_keys_reports_unavailable_on_query_failure() {
    let disposable = TestDatabase::create().await;
    let api_db = disposable.open(DbRole::Api, &[]).await;
    let keys = PostgresApiKeys::new(api_db, Entropy::new());
    let subject = fresh_subject();
    let mint_err = keys
        .mint(
            &MintRequest {
                subject: &subject,
                name: KeyName::parse("broken").expect("valid name"),
            },
            SEED,
        )
        .await
        .expect_err("mint query error");
    assert_eq!(mint_err.code(), error_code::INTERNAL_DB_QUERY);

    let presented = Presented::new("ak_query_failure_probe").expect("valid presented");
    assert_eq!(
        keys.verify_api_key(&presented).await,
        Err(ApiKeyVerifyError::Unavailable)
    );
    disposable.cleanup().await;
}
