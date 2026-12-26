#![expect(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use af_secrets::Shape;
use serde_json::value::RawValue;

use crate::CHECKPOINT_KEY_NAME;
use crate::error::detail;
use crate::projection::Kind;
use crate::secret::{MAX_DATA_BYTES, MAX_NAME_BYTES, SecretBody, SecretName};

fn data(json: &str) -> Box<RawValue> {
    RawValue::from_string(json.to_owned()).expect("the fixture is valid JSON")
}

#[test]
fn should_accept_slug_names_and_refuse_others() {
    for accepted in ["a", "a1", "posthog-query", &"n".repeat(MAX_NAME_BYTES)] {
        SecretName::parse(accepted).expect("within slug rule and bounds");
    }
    for refused in [
        "",
        "my_key",
        "Stripe",
        "a.b",
        "my key",
        &"n".repeat(MAX_NAME_BYTES + 1),
    ] {
        let err = SecretName::parse(refused).expect_err("must be refused");
        assert_eq!(err.detail(), detail::NAME_REQUIRED, "{refused}");
    }
}

#[test]
fn secret_and_fleet_names_accept_the_same_bytes() {
    for byte in 0u8..128u8 {
        let ch = byte as char;
        let mut s = String::with_capacity(1);
        s.push(ch);
        let secret_ok = SecretName::parse(&s).is_ok();
        let slug_ok = af_validate::rules::is_slug_char(ch);
        assert_eq!(secret_ok, slug_ok, "byte 0x{byte:02x} ({ch:?})");
    }
}

#[test]
fn checkpoint_key_name_follows_the_name_rule() {
    assert_eq!(CHECKPOINT_KEY_NAME, "encryption-checkpoint");
    SecretName::parse(CHECKPOINT_KEY_NAME).expect("checkpoint key passes slug rule");
}

#[test]
fn a_multibyte_name_is_refused() {
    let multibyte = "é".repeat(MAX_NAME_BYTES);
    SecretName::parse(&multibyte).expect_err("non-ascii bytes are refused");
}

#[test]
fn only_a_non_empty_object_becomes_a_body() {
    SecretBody::parse(
        &data(r#"{"token":"sk-live","host":"api.example.com"}"#),
        Kind::CustomSecret,
    )
    .expect("valid token sign-in with host");

    SecretBody::parse(&data(r#"{"token":"sk-live"}"#), Kind::CustomSecret)
        .expect_err("custom_secret without host is refused");

    for refused in [
        "{}",
        "[]",
        r#"["provider","anthropic"]"#,
        r#""a string""#,
        "42",
        "null",
        "true",
    ] {
        assert!(
            SecretBody::parse(&data(refused), Kind::PlatformKey).is_err(),
            "{refused} is not a non-empty object"
        );
    }
}

#[test]
fn should_build_projection_from_the_stated_kind() {
    let raw = data(r#"{"token":"tok-live","host":"api.example.com"}"#);
    let custom = SecretBody::parse(&raw, Kind::CustomSecret).expect("custom_secret");
    assert_eq!(custom.projection().kind, Kind::CustomSecret);
    assert_eq!(custom.projection().shape, Some(Shape::Token));
    assert_eq!(custom.projection().host.as_deref(), Some("api.example.com"));

    let platform = SecretBody::parse(&raw, Kind::PlatformKey).expect("platform_key");
    assert_eq!(platform.projection().kind, Kind::PlatformKey);
    assert_eq!(platform.projection().shape, None);
    assert_eq!(platform.projection().host, None);
}

#[test]
fn should_canonicalise_host_before_sealing_so_projection_and_body_agree() {
    let raw = data(r#"{"host":"https://API.Stripe.COM:443/v1","token":"sk_live"}"#);
    let body = SecretBody::parse(&raw, Kind::CustomSecret).expect("valid sign-in");

    assert_eq!(body.host(), Some("api.stripe.com"));
    assert_eq!(body.shape(), Some(Shape::Token));

    let sealed: serde_json::Value = serde_json::from_slice(body.plaintext()).unwrap();
    assert_eq!(
        sealed.get("host").and_then(serde_json::Value::as_str),
        Some("api.stripe.com")
    );

    // URL credentials in `host` must be rejected.
    let with_creds = data(r#"{"host":"https://user:pw@API.Stripe.COM:443/v1","token":"sk_live"}"#);
    SecretBody::parse(&with_creds, Kind::CustomSecret)
        .expect_err("URL credentials in host are rejected");
}

#[test]
fn should_refuse_provider_on_custom_secret_and_platform_key() {
    let raw = data(r#"{"provider":"anthropic","api_key":"sk-live"}"#);
    for kind in [Kind::CustomSecret, Kind::PlatformKey] {
        let err = SecretBody::parse(&raw, kind).expect_err("provider not allowed");
        assert_eq!(err.code(), af_core::error_code::VAULT_DATA_INVALID);
        assert!(err.detail().contains("provider"), "{}", err.detail());
    }
}

#[test]
fn should_enforce_provider_and_webhook_secret_rules() {
    SecretBody::parse(
        &data(r#"{"provider":"openai-compatible","api_key":"sk"}"#),
        Kind::ProviderKey,
    )
    .expect_err("openai-compatible cannot be provider_key");

    SecretBody::parse(
        &data(r#"{"provider":"openai","api_key":"sk"}"#),
        Kind::CustomEndpoint,
    )
    .expect_err("custom_endpoint requires openai-compatible");

    SecretBody::parse(
        &data(r#"{"webhook_secret":"whsec-123"}"#),
        Kind::WebhookSecret,
    )
    .expect("exact webhook_secret shape");

    for bad in [
        r#"{"webhook_secret":""}"#,
        r#"{"webhook_secret":"a","extra":"b"}"#,
        r#"{"token":"a"}"#,
    ] {
        SecretBody::parse(&data(bad), Kind::WebhookSecret).expect_err("bad webhook_secret shape");
    }
}

#[test]
fn the_bound_is_measured_on_the_canonical_form_not_the_request() {
    let padded = format!(
        r#"{{ "host": "api.example.com", "token"{} : "v" }}"#,
        " ".repeat(MAX_DATA_BYTES)
    );
    SecretBody::parse(&data(&padded), Kind::CustomSecret)
        .expect("the canonical form is well under the bound");
}

/// A certificate chain or a cluster file fits: neither is near the ceiling.
#[test]
fn a_secret_of_many_kibibytes_is_stored_whole() {
    let chain = format!(
        r#"{{"host":"api.example.com","token":"{}"}}"#,
        "v".repeat(200 * 1024)
    );
    let body = SecretBody::parse(&data(&chain), Kind::CustomSecret).expect("200 KiB fits");

    assert_eq!(body.plaintext().len(), chain.len());
}

#[test]
fn a_canonical_form_past_the_bound_is_refused() {
    let oversized = format!(
        r#"{{"host":"api.example.com","token":"{}"}}"#,
        "v".repeat(MAX_DATA_BYTES)
    );
    let refused = SecretBody::parse(&data(&oversized), Kind::CustomSecret)
        .expect_err("a body past the bound is not storable");

    assert_eq!(refused.code(), af_core::error_code::VAULT_DATA_TOO_LARGE);
}

#[test]
fn the_canonical_bytes_keep_the_order_the_caller_sent() {
    let body = SecretBody::parse(&data(r#"{"z":"1","a":"2"}"#), Kind::PlatformKey)
        .expect("a valid platform bag");

    assert_eq!(body.plaintext(), br#"{"z":"1","a":"2"}"#);
}

#[test]
fn check_object_bounds_enforces_non_empty_object_and_size_limit() {
    SecretBody::check_object_bounds(&data(r#"{"token":"ok"}"#)).expect("small object fits");
    for invalid in ["{}", "[]", "42"] {
        let err = SecretBody::check_object_bounds(&data(invalid)).expect_err("must reject");
        assert_eq!(err.code(), af_core::error_code::VAULT_DATA_INVALID);
    }
    let oversized = format!(r#"{{"token":"{}"}}"#, "v".repeat(MAX_DATA_BYTES));
    let err = SecretBody::check_object_bounds(&data(&oversized)).expect_err("oversized");
    assert_eq!(err.code(), af_core::error_code::VAULT_DATA_TOO_LARGE);
}

#[test]
fn mcp_token_kind_requires_hostless_token_shape() {
    SecretBody::parse(&data(r#"{"token":"tok_ok"}"#), Kind::McpToken)
        .expect("hostless token object is accepted");
    for rejected in [
        r#"{"token":"tok_ok","host":"api.example.com"}"#,
        r#"{"username":"ops","password":"pw"}"#,
    ] {
        let err = SecretBody::parse(&data(rejected), Kind::McpToken)
            .expect_err("non-token or hosted mcp_token must fail");
        assert_eq!(err.code(), af_core::error_code::VAULT_DATA_INVALID);
    }
}
