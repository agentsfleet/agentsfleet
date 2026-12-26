#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runtime"
)]

use serde_json::{Map, Value, json};

use super::{Refusal, Shape, SignIn, canonical_host};

fn obj(value: &Value) -> Map<String, Value> {
    value.as_object().expect("fixture is object").clone()
}

#[test]
fn each_shape_sets_its_headers() {
    let token = SignIn::parse(&obj(&json!({"token": "tok-123", "host": "API.Stripe.com"})))
        .expect("token shape");
    assert_eq!(token.shape(), Shape::Token);
    assert_eq!(token.host(), Some("api.stripe.com"));
    assert_eq!(token.token(), Some("tok-123"));
    assert_eq!(
        token.headers(),
        vec![("authorization".to_owned(), "Bearer tok-123".to_owned())]
    );
    assert_eq!(token.derived().len(), 0);

    let basic = SignIn::parse(&obj(&json!({
        "username": "alice",
        "password": "secret",
        "host": "https://metrics.example.com:8443/api"
    })))
    .expect("basic shape");
    assert_eq!(basic.shape(), Shape::Basic);
    assert_eq!(basic.host(), Some("metrics.example.com"));
    assert_eq!(
        basic.headers(),
        vec![(
            "authorization".to_owned(),
            "Basic YWxpY2U6c2VjcmV0".to_owned()
        )]
    );
    let derived = basic.derived();
    assert_eq!(derived.len(), 1);
    let first = derived.first().expect("derived basic entry");
    assert_eq!(first.0, "basic");
    assert_eq!(first.1.as_str(), "YWxpY2U6c2VjcmV0");

    let headers = SignIn::parse(&obj(&json!({
        "headers": {"X-API-Key": "k-99", "X-Tenant": "acme"}
    })))
    .expect("headers shape");
    assert_eq!(headers.shape(), Shape::Headers);
    assert_eq!(headers.host(), None);
    assert_eq!(
        headers.headers(),
        vec![
            ("X-API-Key".to_owned(), "k-99".to_owned()),
            ("X-Tenant".to_owned(), "acme".to_owned()),
        ]
    );
    assert_eq!(
        headers.header_names_lower(),
        vec!["x-api-key".to_owned(), "x-tenant".to_owned()]
    );
}

#[test]
fn should_refuse_fields_outside_a_shape() {
    let cases = [
        (json!({}), Refusal::InvalidShape),
        (json!({"api_key": "k"}), Refusal::InvalidShape),
        (
            json!({"token": "t", "password": "p"}),
            Refusal::InvalidShape,
        ),
        (json!({"token": "t", "extra": "x"}), Refusal::InvalidShape),
        (
            json!({"token": "t", "provider": "openai"}),
            Refusal::ProviderNotAllowed,
        ),
        (json!({"token": ""}), Refusal::EmptyValue),
        (
            json!({"token": "bad\r\nheader"}),
            Refusal::InvalidHeaderValue,
        ),
        (
            json!({"username": "", "password": "p"}),
            Refusal::EmptyValue,
        ),
        (
            json!({"username": "u", "password": ""}),
            Refusal::EmptyValue,
        ),
        (json!({"headers": {}}), Refusal::EmptyHeaders),
        (
            json!({"headers": {"Host": "evil.example"}}),
            Refusal::ForbiddenHostHeader,
        ),
        (
            json!({"headers": {"host": "evil.example"}}),
            Refusal::ForbiddenHostHeader,
        ),
        (
            json!({"headers": {"Bad Name": "v"}}),
            Refusal::InvalidHeaderName,
        ),
        (
            json!({"headers": {"X-Key": "a", "x-key": "b"}}),
            Refusal::InvalidHeaderName,
        ),
        (json!({"headers": {"X-Key": ""}}), Refusal::EmptyValue),
        (
            json!({"headers": {"X-Key": "a\nb"}}),
            Refusal::InvalidHeaderValue,
        ),
        (
            json!({"token": "t", "host": "not a host"}),
            Refusal::InvalidHost,
        ),
        (json!({"token": "t", "host": ""}), Refusal::InvalidHost),
        (
            json!({"token": "t", "host": "https://user:pass@api.example.com"}),
            Refusal::InvalidHost,
        ),
        (
            json!({"token": "t", "host": "https://user@api.example.com"}),
            Refusal::InvalidHost,
        ),
        (
            json!({"token": "t", "host": "https://@api.example.com"}),
            Refusal::InvalidHost,
        ),
        (
            json!({"token": "t", "host": "ftp://api.example.com"}),
            Refusal::InvalidHost,
        ),
        (
            json!({"token": "t", "host": "api..example.com"}),
            Refusal::InvalidHost,
        ),
        (json!({"token": "t", "host": 42}), Refusal::InvalidHost),
        (json!({"token": 42}), Refusal::EmptyValue),
        (
            json!({"username": 42, "password": "p"}),
            Refusal::EmptyValue,
        ),
        (
            json!({"username": "u", "password": 42}),
            Refusal::EmptyValue,
        ),
        (json!({"headers": 42}), Refusal::EmptyHeaders),
        (json!({"headers": {"X-Key": 42}}), Refusal::EmptyValue),
        (
            json!({"username": "a:b", "password": "p"}),
            Refusal::InvalidHeaderValue,
        ),
        (
            json!({"username": "u", "password": "p\n"}),
            Refusal::InvalidHeaderValue,
        ),
    ];
    for (body, expected) in cases {
        let err = SignIn::parse(&obj(&body)).expect_err("must refuse");
        assert_eq!(err, expected, "body {body}");
        assert_ne!(err.detail(), "");
    }
}

#[test]
fn should_refuse_triple_slash_userinfo_host() {
    for bad in [
        "https:///@api.example.com",
        "/@api.example.com",
        "///@api.example.com",
        r"https://\/@api.example.com",
        "https:/@api.example.com?://x",
        r"https:\@api.example.com?://x",
        "https:@api.example.com?://x",
        r"https:\@api.example.com",
        "https:///api.example.com?://x",
        "ftp://api.example.com",
    ] {
        assert_eq!(canonical_host(bad), None, "raw {bad}");
        let err = SignIn::parse(&obj(&json!({"token": "t", "host": bad})))
            .expect_err("must refuse malformed @ authority");
        assert_eq!(err, Refusal::InvalidHost, "raw {bad}");
    }
}

#[test]
fn canonical_host_is_idempotent_including_ipv6_literals() {
    for raw in [
        "API.Stripe.com",
        "https://API.Stripe.com:443/v1",
        "127.0.0.1:8080",
        "[::1]:80",
        "::1",
    ] {
        let once = canonical_host(raw).expect("valid host");
        let twice = canonical_host(&once).expect("idempotent");
        assert_eq!(once, twice, "raw {raw}");
    }
}

#[test]
fn debug_never_renders_credential_values() {
    let token = SignIn::parse(&obj(&json!({"token": "super-secret-token"}))).expect("token");
    let basic = SignIn::parse(&obj(&json!({
        "username": "u",
        "password": "super-secret-password"
    })))
    .expect("basic");
    let headers = SignIn::parse(&obj(&json!({"headers": {"X-Api-Key": "super-secret-hdr"}})))
        .expect("headers");
    assert!(!format!("{token:?}").contains("super-secret-token"));
    assert!(!format!("{basic:?}").contains("super-secret-password"));
    assert!(!format!("{headers:?}").contains("super-secret-hdr"));
}
