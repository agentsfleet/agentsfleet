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
