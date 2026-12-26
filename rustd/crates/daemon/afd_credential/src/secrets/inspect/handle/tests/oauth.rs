use super::*;

const REFRESH: Exchange = Exchange::OAuthRefresh {
    allowed_accounts_bases: &af_core::credential::ZOHO_ACCOUNTS_SERVERS,
};

#[test]
fn incomplete_refresh_handles_require_reconnection() {
    for raw in [
        r#"{"app":"zoho"}"#,
        r#"{"app":"zoho","refresh_token":""}"#,
        r#"{"app":"zoho","refresh_token":null}"#,
        r#"{"app":"zoho","refresh_token":42}"#,
        r#"{"app":"zoho","refresh_token":{}}"#,
    ] {
        assert!(!usable(raw, "zoho", Supply::OnDemand, REFRESH));
    }
}

#[test]
fn a_refresh_handle_requires_its_bound_connector_and_trusted_accounts_server() {
    let valid =
        r#"{"app":"zoho","refresh_token":"private","accounts_base":"https://accounts.zoho.com"}"#;
    assert!(usable(valid, "zoho", Supply::OnDemand, REFRESH));
    assert!(!usable(valid, "jira", Supply::OnDemand, REFRESH));
    assert!(!usable(
        r#"{"app":"zoho","refresh_token":"private","accounts_base":"https://attacker.example"}"#,
        "zoho",
        Supply::OnDemand,
        REFRESH
    ));
    assert!(usable(
        r#"{"app":"jira","refresh_token":"private"}"#,
        "jira",
        Supply::OnDemand,
        REFRESH
    ));
}
