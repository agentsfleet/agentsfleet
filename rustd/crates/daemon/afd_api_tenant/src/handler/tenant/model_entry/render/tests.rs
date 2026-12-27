#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking on an unmet precondition"
)]

use super::*;
use afd_credential::provider::Entry;

/// When every fixture row was stored.
const STORED_AT: jiff::Timestamp = jiff::Timestamp::constant(1_760_000_000, 0);

/// The tenant every fixture row belongs to.
fn tenant() -> Uuid7 {
    Uuid7::parse("019329c5-0000-7000-8000-000000000001").expect("the fixture tenant is canonical")
}

/// A stored row, priced and credentialled unless a test says otherwise.
fn entry(id: &str, model: &str) -> Entry {
    Entry {
        id: Uuid7::parse(id).expect("the fixture entry id is canonical"),
        model_name: model.into(),
        secret_ref: "openai-prod".into(),
        workspace_id: None,
        created_at: STORED_AT,
    }
}

/// A credential the vault cannot describe degrades rather than failing the
/// page: the row still lists, as an opaque secret holding no key and
/// carrying none of the descriptors it could not be told.
///
/// This is the dangling-reference case the module note names — a credential
/// deleted out of band must not cost a tenant the other nineteen rows.
#[test]
fn should_degrade_a_row_whose_credential_the_vault_cannot_describe() {
    let page = RegistryPage {
        rows: vec![RegistryRow {
            entry: entry("019329c5-0000-7000-8000-0000000000e2", "claude-opus-5"),
            credential: None,
            rate: None,
            active: false,
        }],
        next: None,
        platform_default: None,
    };

    let response = rendered(&page, &tenant(), 25);
    let row = response
        .models
        .first()
        .expect("the page carries its one row");

    assert_eq!(row.provider, None);
    assert_eq!(row.kind, afd_vault::Kind::CustomSecret.as_str());
    assert_eq!(row.base_url, None);
    assert!(!row.has_key);
    assert_eq!(row.context_cap_tokens, None);
    assert_eq!(row.input_nanos_per_mtok, None);
    assert_eq!(row.cached_input_nanos_per_mtok, None);
    assert_eq!(row.output_nanos_per_mtok, None);
    assert!(!row.active);
}
