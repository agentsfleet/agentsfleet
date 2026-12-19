#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use garde::Validate as _;

use super::{
    CreateModelEntryRequest, ModelEntriesResponse, ModelEntryRow, PlatformDefaultRow,
    UpdateModelEntryRequest,
};

/// Postgres refuses NUL inside `text`; a model id or secret ref carrying one must be
/// the caller's 400, not the store's 500.
#[test]
fn a_model_id_with_a_nul_is_refused_at_the_boundary() {
    let update = UpdateModelEntryRequest {
        model_id: "gpt\0-6".to_owned(),
    };
    let report = update.validate().expect_err("a NUL must be refused");
    assert!(
        report.to_string().contains(af_validate::rules::HAS_NUL),
        "{report}"
    );
    UpdateModelEntryRequest {
        model_id: "gpt-6".to_owned(),
    }
    .validate()
    .expect("a clean id passes");
    let create: CreateModelEntryRequest = serde_json::from_str(
        r#"{"model_id":"a\u0000b","workspace_id":"0199a6f0-1c2d-7e3f-8a4b-5c6d7e8f9a0b","secret_ref":"k"}"#,
    )
    .expect("decodes");
    assert!(
        create
            .validate()
            .expect_err("refused")
            .to_string()
            .contains(af_validate::rules::HAS_NUL)
    );
    let nul_secret: CreateModelEntryRequest = serde_json::from_str(
        r#"{"model_id":"gpt-6","workspace_id":"0199a6f0-1c2d-7e3f-8a4b-5c6d7e8f9a0b","secret_ref":"a\u0000b"}"#,
    )
    .expect("decodes");
    assert!(
        nul_secret
            .validate()
            .expect_err("NUL in secret_ref refused")
            .to_string()
            .contains(af_validate::rules::HAS_NUL)
    );
}

/// A row with nothing the catalogue or the vault could tell us about.
fn bare() -> ModelEntryRow<'static> {
    ModelEntryRow {
        id: "0195b4ba-8d3a-7f13-8abc-cd0000000002",
        model_id: "claude-opus-5",
        secret_ref: "anthropic-prod",
        workspace_id: Some("0199a6f0-1c2d-7e3f-8a4b-5c6d7e8f9a0b"),
        provider: None,
        kind: "custom_secret",
        base_url: None,
        has_key: false,
        display_name: None,
        context_cap_tokens: None,
        input_nanos_per_mtok: None,
        cached_input_nanos_per_mtok: None,
        output_nanos_per_mtok: None,
        active: false,
        created_at: jiff::Timestamp::constant(1_777_507_200, 0),
    }
}

#[test]
fn a_row_the_vault_cannot_describe_carries_no_descriptor_keys_at_all() {
    let body = serde_json::to_string(&bare()).expect("the row serializes");

    assert_eq!(
        body,
        r#"{"id":"0195b4ba-8d3a-7f13-8abc-cd0000000002","model_id":"claude-opus-5","secret_ref":"anthropic-prod","workspace_id":"0199a6f0-1c2d-7e3f-8a4b-5c6d7e8f9a0b","kind":"custom_secret","has_key":false,"active":false,"created_at":"2026-04-30T00:00:00Z"}"#
    );
}

#[test]
fn an_empty_page_still_carries_both_navigation_keys() {
    let body = serde_json::to_string(&ModelEntriesResponse {
        models: vec![],
        total: None,
        next_cursor: None,
        platform_default_available: false,
        platform_default: None,
    })
    .expect("the page serializes");

    assert_eq!(
        body,
        r#"{"models":[],"total":null,"next_cursor":null,"platform_default_available":false}"#
    );
}

#[test]
fn a_configured_default_rides_beside_the_flag_that_announces_it() {
    let body = serde_json::to_string(&ModelEntriesResponse {
        models: vec![],
        total: None,
        next_cursor: Some("token".to_owned()),
        platform_default_available: true,
        platform_default: Some(PlatformDefaultRow {
            provider: "anthropic",
            model: "claude-sonnet-5",
            display_name: Some("Sonnet 5"),
            context_cap_tokens: 200_000,
            input_nanos_per_mtok: Some(3_000_000),
            cached_input_nanos_per_mtok: None,
            output_nanos_per_mtok: None,
        }),
    })
    .expect("the page serializes");

    assert_eq!(
        body,
        r#"{"models":[],"total":null,"next_cursor":"token","platform_default_available":true,"platform_default":{"provider":"anthropic","model":"claude-sonnet-5","display_name":"Sonnet 5","context_cap_tokens":200000,"input_nanos_per_mtok":"3000000"}}"#
    );
}

#[test]
fn a_create_body_refuses_a_field_this_daemon_does_not_know() {
    let refused = serde_json::from_str::<CreateModelEntryRequest>(
        r#"{"model_id":"claude-opus-5","workspace_id":"0199a6f0-1c2d-7e3f-8a4b-5c6d7e8f9a0b","secret_ref":"anthropic-prod","nickname":"prod"}"#,
    )
    .expect_err("a closed request refuses a key it does not carry");

    assert!(
        refused.to_string().starts_with("unknown field `nickname`"),
        "and names the key, which is what reaches the operator's log: {refused}"
    );
}

#[test]
fn a_create_body_this_daemon_does_carry_still_parses() {
    let parsed: CreateModelEntryRequest = serde_json::from_str(
        r#"{"model_id":"claude-opus-5","workspace_id":"0199a6f0-1c2d-7e3f-8a4b-5c6d7e8f9a0b","secret_ref":"anthropic-prod"}"#,
    )
    .expect("every field is one this build carries");

    assert_eq!(parsed.model_id, "claude-opus-5");
    assert_eq!(parsed.secret_ref, "anthropic-prod");
}
