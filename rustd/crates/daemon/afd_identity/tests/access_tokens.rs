//! An access token is what a person granted an app, and the app chose its
//! audience. It proves a sign-in on no plane but the MCP server's, whatever it
//! names there.

use afd_auth::plane::Plane;
use afd_auth::verifier::{TokenUse, VerifyError};

use crate::support::signing::{
    AUDIENCE, CLI_CLIENT, ISSUER, KID, MCP_RESOURCE, NOT_EXPIRED, verify_typed,
};

fn token_for(aud: &str, rest: &str) -> String {
    format!(
        "{{\"sub\":\"user_x\",\"iss\":\"{ISSUER}\",\"aud\":\"{aud}\",\"exp\":{NOT_EXPIRED}{rest}}}"
    )
}

fn issued_for(plane: Plane, typ: &str, payload: &str) -> Result<TokenUse, VerifyError> {
    let header = format!("{{\"alg\":\"RS256\",\"typ\":\"{typ}\",\"kid\":\"{KID}\"}}");
    verify_typed(plane, &header, payload).map(|claims| claims.issued_for)
}

/// Asked for in the API's or the CLI's name, and spelled each way an issuer may.
#[test]
fn an_access_token_is_good_at_the_mcp_server_alone() {
    for typ in ["at+jwt", "AT+JWT", "application/at+jwt"] {
        for aud in [AUDIENCE, CLI_CLIENT] {
            assert_eq!(
                issued_for(Plane::Tenant, typ, &token_for(aud, "")),
                Err(VerifyError::AudienceMismatch),
                "{typ} for {aud}"
            );
        }
        assert_eq!(
            issued_for(Plane::Mcp, typ, &token_for(MCP_RESOURCE, "")),
            Ok(TokenUse::McpGrant),
            "{typ}"
        );
    }
}

/// An issuer that names no type still says who holds the token.
#[test]
fn a_token_another_client_holds_is_no_cli_sign_in() {
    let verdict = |rest: &str| issued_for(Plane::Tenant, "JWT", &token_for(CLI_CLIENT, rest));
    for claim in ["azp", "client_id"] {
        let own = format!(",\"{claim}\":\"{CLI_CLIENT}\"");
        assert_eq!(verdict(&own), Ok(TokenUse::CliIdentity), "{claim}");
        let others = format!(",\"{claim}\":\"some_app\"");
        assert_eq!(
            verdict(&others),
            Err(VerifyError::AudienceMismatch),
            "{claim}"
        );
    }
}

/// A browser session names the page it was made on as its holder, and no client.
#[test]
fn a_browser_session_keeps_its_origin_and_has_no_client() {
    let verdict = |rest: &str| issued_for(Plane::Tenant, "JWT", &token_for(AUDIENCE, rest));
    assert_eq!(
        verdict(",\"azp\":\"https://app.agentsfleet.net\""),
        Ok(TokenUse::BrowserSession)
    );
    assert_eq!(
        verdict(",\"client_id\":\"some_app\""),
        Err(VerifyError::AudienceMismatch)
    );
}
