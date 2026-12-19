use super::{parse_writable_kind, writable_checkpoint, writable_name};
use afd_vault::{Kind, SecretName};
use axum::response::IntoResponse as _;

#[test]
fn only_the_checkpoint_key_name_is_refused_as_reserved() {
    let reserved = SecretName::parse(afd_vault::CHECKPOINT_KEY_NAME);
    let refused = reserved
        .map(|name| writable_checkpoint(&name).map_err(|refusal| refusal.into_response().status()));
    assert!(matches!(refused, Ok(Err(http::StatusCode::FORBIDDEN))));
    for free in ["encryption-checkpoint2", "checkpoint", "stripe"] {
        let passed = SecretName::parse(free).map(|name| writable_name(&name).is_ok());
        assert!(matches!(passed, Ok(true)), "{free}");
    }
    let connector = SecretName::parse("github");
    let conn_refused = connector
        .map(|name| writable_name(&name).map_err(|refusal| refusal.into_response().status()));
    assert!(matches!(
        conn_refused,
        Ok(Err(http::StatusCode::BAD_REQUEST))
    ));
}

#[test]
fn writable_kinds_accept_five_and_refuse_internal_kinds() {
    for raw in [
        "custom_secret",
        "provider_key",
        "custom_endpoint",
        "platform_key",
        "webhook_secret",
    ] {
        assert!(parse_writable_kind(raw).is_ok(), "{raw}");
    }
    for raw in ["connection", "encryption_key", "unknown", ""] {
        assert!(parse_writable_kind(raw).is_err(), "{raw}");
    }
    assert_eq!(
        parse_writable_kind("custom_secret").ok(),
        Some(Kind::CustomSecret)
    );
}

#[test]
fn read_body_refuses_empty_and_check_stored_kind_refuses_internal_kinds() {
    let empty = super::read_body::<serde_json::Value>(&axum::body::Bytes::new());
    assert!(empty.err().is_some());

    let Ok(name) = SecretName::parse("sample-secret") else {
        return;
    };
    for internal in [Kind::Connection, Kind::EncryptionKey] {
        let refused = super::check_stored_kind_writable(internal, false, &name);
        assert!(refused.is_err(), "{internal:?} must be refused on PUT");
    }

    let Ok(raw_provider) = serde_json::value::RawValue::from_string(
        r#"{"provider":"anthropic","api_key":"k"}"#.into(),
    ) else {
        return;
    };
    let Ok(provider_body) = afd_vault::SecretBody::parse(&raw_provider, Kind::ProviderKey) else {
        return;
    };
    assert!(
        super::super::host::parse_replaces(Some("old"), &name, &provider_body, "test")
            .err()
            .is_some()
    );

    let Ok(raw_hostless) = serde_json::value::RawValue::from_string(r#"{"token":"tok"}"#.into())
    else {
        return;
    };
    let Ok(hostless_body) = afd_vault::SecretBody::parse(&raw_hostless, Kind::CustomSecret) else {
        return;
    };
    assert!(
        super::super::host::parse_replaces(Some("old"), &name, &hostless_body, "test")
            .err()
            .is_some()
    );
}

#[cfg(feature = "test-util")]
#[derive(Debug)]
struct StubSecrets {
    holder: fn() -> afd_vault::Result<Option<String>>,
    replacing: fn() -> afd_vault::Result<afd_vault::ReplaceHost>,
}

#[cfg(feature = "test-util")]
impl crate::services::WorkspaceSecrets for StubSecrets {
    fn store(
        &self,
        _: &af_core::id::Uuid7,
        _: &SecretName,
        _: &afd_vault::SecretBody,
        _: jiff::Timestamp,
    ) -> impl Future<Output = afd_vault::Result<()>> + Send {
        std::future::ready(Ok(()))
    }

    fn store_replacing(
        &self,
        _: &af_core::id::Uuid7,
        _: &SecretName,
        _: &afd_vault::SecretBody,
        _: &SecretName,
        _: &str,
        _: jiff::Timestamp,
    ) -> impl Future<Output = afd_vault::Result<afd_vault::ReplaceHost>> + Send {
        std::future::ready((self.replacing)())
    }

    fn list(
        &self,
        _: &af_core::id::Uuid7,
    ) -> impl Future<Output = afd_vault::Result<Vec<afd_vault::SecretSummary>>> + Send {
        std::future::ready(Ok(Vec::new()))
    }

    fn replace_locked<E, F>(
        &self,
        _: &af_core::id::Uuid7,
        _: &SecretName,
        _: F,
    ) -> impl Future<Output = afd_vault::Result<Result<(), E>>> + Send
    where
        E: Send,
        F: FnOnce(Kind) -> Result<afd_vault::SecretBody, E> + Send,
    {
        std::future::ready(Ok(Ok(())))
    }

    fn remove(
        &self,
        _: &af_core::id::Uuid7,
        _: &SecretName,
    ) -> impl Future<Output = afd_vault::Result<afd_vault::Deleted>> + Send {
        std::future::ready(Ok(afd_vault::Deleted::AlreadyAbsent))
    }

    fn find_host_holder(
        &self,
        _: &af_core::id::Uuid7,
        _: &str,
    ) -> impl Future<Output = afd_vault::Result<Option<String>>> + Send {
        std::future::ready((self.holder)())
    }

    fn find_host_holders(
        &self,
        _: &af_core::id::Uuid7,
        _: &[&str],
    ) -> impl Future<Output = afd_vault::Result<Vec<(String, String)>>> + Send {
        std::future::ready(Ok(Vec::new()))
    }
}

#[cfg(feature = "test-util")]
#[tokio::test]
async fn host_conflict_refusals_and_store_replacing_errors_map_every_arm() {
    let Ok(ws) = af_core::id::Uuid7::parse("019f0000-0000-7000-8000-000000000001") else {
        return;
    };
    let Ok(name) = SecretName::parse("new-secret") else {
        return;
    };
    let Ok(old) = SecretName::parse("old-secret") else {
        return;
    };
    let Ok(raw) = serde_json::value::RawValue::from_string(
        r#"{"host":"api.example.test","token":"tok"}"#.into(),
    ) else {
        return;
    };
    let Ok(body) = afd_vault::SecretBody::parse(&raw, Kind::CustomSecret) else {
        return;
    };

    let none_stub = StubSecrets {
        holder: || Ok(None),
        replacing: || Err(afd_vault::error::host_taken_sample()),
    };
    assert_eq!(
        super::super::host::put_host_conflict_refusal(&none_stub, &ws, "api.example.test", "ev")
            .await
            .into_response()
            .status(),
        http::StatusCode::CONFLICT
    );
    let err_taken = super::super::write_created_with(
        &none_stub,
        jiff::Timestamp::UNIX_EPOCH,
        &ws,
        &name,
        &body,
        Some(&old),
    )
    .await
    .err()
    .map(|r| r.into_response().status());
    assert_eq!(err_taken, Some(http::StatusCode::CONFLICT));

    let fault_stub = StubSecrets {
        holder: || Err(afd_vault::error::still_referenced_sample()),
        replacing: || Err(afd_vault::error::still_referenced_sample()),
    };
    assert_eq!(
        super::super::host::host_conflict_refusal(&fault_stub, &ws, "api.example.test", "ev")
            .await
            .into_response()
            .status(),
        http::StatusCode::CONFLICT
    );
    assert_eq!(
        super::super::host::put_host_conflict_refusal(&fault_stub, &ws, "api.example.test", "ev")
            .await
            .into_response()
            .status(),
        http::StatusCode::CONFLICT
    );
    let err_other = super::super::write_created_with(
        &fault_stub,
        jiff::Timestamp::UNIX_EPOCH,
        &ws,
        &name,
        &body,
        Some(&old),
    )
    .await
    .err()
    .map(|r| r.into_response().status());
    assert_eq!(err_other, Some(http::StatusCode::CONFLICT));
}
