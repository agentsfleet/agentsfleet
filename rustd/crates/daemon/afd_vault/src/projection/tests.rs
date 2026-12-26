#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use super::{Kind, Projection};
use af_secrets::{Shape, SignIn};
use serde_json::{Map, Value};

fn object(json: &str) -> Map<String, Value> {
    match serde_json::from_str(json).expect("the fixture is an object") {
        Value::Object(map) => map,
        _not_an_object => unreachable!("the fixture is written as an object"),
    }
}

#[test]
fn every_kind_round_trips_through_its_stored_spelling() {
    assert_eq!(Kind::ALL.len(), 8);
    for kind in Kind::ALL {
        assert_eq!(Kind::parse(kind.as_str()), Some(kind));
    }
}

#[test]
fn an_unknown_spelling_is_refused_rather_than_defaulted() {
    assert_eq!(Kind::parse("managed_identity"), None);
    assert_eq!(Kind::parse(""), None);
    assert_eq!(Kind::parse("PROVIDER_KEY"), None);
}

#[test]
fn a_named_provider_projects_provider_and_has_key() {
    let projected = Projection::for_non_custom(
        Kind::ProviderKey,
        &object(r#"{"provider":"anthropic","api_key":"sk-live"}"#),
    );

    assert_eq!(projected.kind, Kind::ProviderKey);
    assert_eq!(projected.provider.as_deref(), Some("anthropic"));
    assert!(projected.has_key);
    assert_eq!(projected.base_url, None);
    assert_eq!(projected.host, None);
    assert_eq!(projected.shape, None);
}

#[test]
fn a_custom_secret_projects_host_and_shape() {
    let map = object(r#"{"host":"API.Stripe.COM","token":"tok"}"#);
    let sign_in = SignIn::parse(&map).expect("valid sign-in");
    let projected = Projection::for_custom_secret(&sign_in, &map);

    assert_eq!(projected.kind, Kind::CustomSecret);
    assert_eq!(projected.host.as_deref(), Some("api.stripe.com"));
    assert_eq!(projected.shape, Some(Shape::Token));
    assert_eq!(projected.provider, None);
    assert_eq!(projected.base_url, None);
}

#[test]
fn non_custom_kinds_never_set_host_or_shape_even_when_body_has_host() {
    let mail =
        object(r#"{"host":"smtp.resend.com","port":587,"username":"resend","password":"p"}"#);
    for kind in [
        Kind::PlatformKey,
        Kind::Connection,
        Kind::WebhookSecret,
        Kind::EncryptionKey,
    ] {
        let projected = Projection::for_non_custom(kind, &mail);
        assert_eq!(projected.kind, kind);
        assert_eq!(projected.host, None, "{kind:?}");
        assert_eq!(projected.shape, None, "{kind:?}");
    }
}

#[test]
fn a_base_url_carrying_userinfo_is_omitted_rather_than_rewritten() {
    let projected = Projection::for_non_custom(
        Kind::CustomEndpoint,
        &object(
            r#"{"provider":"openai-compatible","base_url":"https://user:pw@gw.example.com:8443/v1"}"#,
        ),
    );

    assert_eq!(projected.kind, Kind::CustomEndpoint);
    assert_eq!(projected.base_url, None);
}

#[test]
fn an_at_sign_after_the_authority_is_an_ordinary_path_byte() {
    for url in [
        "https://gw.example.com/v1/models@latest",
        "https://gw.example.com/v1?tag=a@b",
        "https://gw.example.com/v1#a@b",
    ] {
        let body = format!(r#"{{"provider":"openai-compatible","base_url":"{url}"}}"#);
        let projected = Projection::for_non_custom(Kind::CustomEndpoint, &object(&body));
        assert_eq!(projected.base_url.as_deref(), Some(url), "{url}");
    }
}

#[test]
fn userinfo_a_parser_finds_past_an_empty_authority_is_omitted() {
    for url in [r"https:///u:p@h/v1", r"https://\t/u:p@h"] {
        let body = format!(r#"{{"provider":"openai-compatible","base_url":"{url}"}}"#);
        assert_eq!(
            Projection::for_non_custom(Kind::CustomEndpoint, &object(&body)).base_url,
            None,
            "{url}"
        );
    }
}
