#![expect(
    clippy::expect_used,
    reason = "unit tests assert preconditions by panicking loudly"
)]

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use afd_db::test_util::unreachable_db;
use jiff::Timestamp;
use serde_json::value::RawValue;

use crate::{Kind, SecretBody, SecretName, Vault};

#[tokio::test]
async fn create_replacing_refuses_mismatched_host_or_kind_before_db() {
    let vault = Vault::new(
        unreachable_db(),
        Arc::new(Kek::from_bytes([7; 32])),
        Entropy::new(),
    );
    let workspace = Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e01").expect("ws");
    let name = SecretName::parse("new-key").expect("name");
    let replaces = SecretName::parse("old-key").expect("replaces");
    let raw = RawValue::from_string(r#"{"token":"x","host":"api.example.com"}"#.to_owned())
        .expect("json");
    let body = SecretBody::parse(&raw, Kind::CustomSecret).expect("body");

    let err = vault
        .create_replacing(
            &workspace,
            &name,
            &body,
            &replaces,
            "other.example.com",
            Timestamp::UNIX_EPOCH,
        )
        .await
        .expect_err("mismatched host must fail");
    assert!(err.is_kind_mismatch());
}
