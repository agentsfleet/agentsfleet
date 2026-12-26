use super::{
    DETAIL_KIND_CONNECTION, DETAIL_KIND_ENCRYPTION_KEY, DETAIL_KIND_INVALID, DETAIL_KIND_MCP_TOKEN,
    parse_writable_kind, writable_checkpoint,
};
use af_core::error_code;
use afd_vault::{Kind, SecretName};
use axum::response::IntoResponse as _;

async fn decode_refusal(refusal: crate::handler::Refusal) -> (http::StatusCode, serde_json::Value) {
    let response = refusal.into_response();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024)
        .await
        .unwrap_or_default();
    let json = serde_json::from_slice(&bytes).unwrap_or_default();
    (status, json)
}

#[test]
fn only_the_checkpoint_key_name_is_refused_as_reserved() {
    let reserved = SecretName::parse(afd_vault::CHECKPOINT_KEY_NAME);
    let refused = reserved
        .map(|name| writable_checkpoint(&name).map_err(|refusal| refusal.into_response().status()));
    assert!(matches!(refused, Ok(Err(http::StatusCode::FORBIDDEN))));
    for free in ["encryption-checkpoint2", "checkpoint", "stripe"] {
        let passed = SecretName::parse(free).map(|name| writable_checkpoint(&name).is_ok());
        assert!(matches!(passed, Ok(true)), "{free}");
    }
}

#[tokio::test]
async fn writable_kinds_accept_five_and_refuse_internal_kinds()
-> Result<(), Box<dyn std::error::Error>> {
    for raw in [
        "custom_secret",
        "provider_key",
        "custom_endpoint",
        "platform_key",
        "webhook_secret",
    ] {
        assert!(parse_writable_kind(raw).is_ok(), "{raw}");
    }
    assert_eq!(
        parse_writable_kind("custom_secret").ok(),
        Some(Kind::CustomSecret)
    );
    for (raw, expected_detail) in [
        ("connection", DETAIL_KIND_CONNECTION),
        ("encryption_key", DETAIL_KIND_ENCRYPTION_KEY),
        ("mcp_token", DETAIL_KIND_MCP_TOKEN),
        ("unknown", DETAIL_KIND_INVALID),
        ("", DETAIL_KIND_INVALID),
    ] {
        let refusal = parse_writable_kind(raw)
            .err()
            .ok_or_else(|| format!("{raw} must be refused"))?;
        let (status, body) = decode_refusal(refusal).await;
        assert_eq!(status, http::StatusCode::BAD_REQUEST, "{raw}");
        assert_eq!(
            body.get("error_code").and_then(serde_json::Value::as_str),
            Some(error_code::INVALID_REQUEST.as_str()),
            "{raw}"
        );
        assert_eq!(
            body.get("detail").and_then(serde_json::Value::as_str),
            Some(expected_detail),
            "{raw}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn read_body_refuses_empty_and_check_stored_kind_refuses_internal_kinds()
-> Result<(), Box<dyn std::error::Error>> {
    let empty_refusal = super::read_body::<serde_json::Value>(&axum::body::Bytes::new())
        .err()
        .ok_or("empty body must be refused")?;
    let (empty_status, empty_body) = decode_refusal(empty_refusal).await;
    assert_eq!(empty_status, http::StatusCode::BAD_REQUEST);
    assert_eq!(
        empty_body
            .get("error_code")
            .and_then(serde_json::Value::as_str),
        Some(error_code::INVALID_REQUEST.as_str())
    );

    let name = SecretName::parse("sample-secret")?;
    for (internal, expected_detail) in [
        (Kind::Connection, DETAIL_KIND_CONNECTION),
        (Kind::EncryptionKey, DETAIL_KIND_ENCRYPTION_KEY),
        (Kind::McpToken, DETAIL_KIND_MCP_TOKEN),
    ] {
        let refusal = super::check_stored_kind_writable(internal, false, &name)
            .err()
            .ok_or_else(|| format!("{internal:?} must be refused on PUT"))?;
        let (status, body) = decode_refusal(refusal).await;
        assert_eq!(status, http::StatusCode::BAD_REQUEST, "{internal:?}");
        assert_eq!(
            body.get("error_code").and_then(serde_json::Value::as_str),
            Some(error_code::INVALID_REQUEST.as_str()),
            "{internal:?}"
        );
        assert_eq!(
            body.get("detail").and_then(serde_json::Value::as_str),
            Some(expected_detail),
            "{internal:?}"
        );
    }
    Ok(())
}
