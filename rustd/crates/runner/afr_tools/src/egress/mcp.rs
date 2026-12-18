//! Resolves authentication headers for configured workspace MCP servers
//! through [`af_secrets::SignIn`] shapes, enforcing connect-time host binding.

use af_egress::Error;
use guffbolt::tools::outbound::Refused;

use super::refused;
use crate::run::Run;

/// Resolves authentication headers for a configured workspace MCP server.
///
/// Every MCP server secret is read through `af_secrets::SignIn::parse` with
/// no field-name guessing. If the secret carries a `host`, it must equal the
/// canonical host of `admitted_url` (hard connect-time fence).
pub(super) async fn resolve_mcp_headers(
    tool: &str,
    run: &Run<'_>,
    requested_url: &str,
    admitted_url: &str,
) -> Result<Vec<(String, String)>, Refused> {
    let Some(server) = run
        .mcp_servers
        .iter()
        .find(|s| s.endpoint_url == requested_url || s.endpoint_url == admitted_url)
    else {
        return Ok(Vec::new());
    };
    let auth_kind = server.auth_kind.as_ref();
    if auth_kind == "none" {
        return Ok(Vec::new());
    }
    let Some(secret_name) = server.secret_name.as_deref() else {
        return Err(refused(
            tool,
            run.run_id,
            &Error::secret_not_found(server.slug.as_ref(), "token"),
        ));
    };
    let sign_in = {
        let egress = run.egress.lock().await;
        let statics = egress.statics();
        let missing = || {
            refused(
                tool,
                run.run_id,
                &Error::secret_not_found(secret_name, "token"),
            )
        };
        statics
            .sign_in(secret_name)
            .ok_or_else(missing)?
            .map_err(|invalid| {
                let mut err = missing();
                err.detail = format!(
                    "Secret '{secret_name}' cannot authenticate MCP server: {}",
                    invalid.detail()
                );
                err
            })?
    };

    if let Some(bound_host) = sign_in.host() {
        let admitted_host = af_egress::canonical_host(admitted_url);
        if admitted_host.as_deref() != Some(bound_host) {
            return Err(refused(
                tool,
                run.run_id,
                &Error::credential_host_not_allowed(
                    secret_name,
                    admitted_host.as_deref().unwrap_or_default(),
                ),
            ));
        }
    }

    match auth_kind {
        "bearer_secret" => Ok(sign_in.headers()),
        "header_secret" => {
            let token = sign_in.token().ok_or_else(|| {
                refused(
                    tool,
                    run.run_id,
                    &Error::secret_not_found(secret_name, "token"),
                )
            })?;
            let header_name = server.auth_header.as_deref().unwrap_or("x-api-key");
            Ok(vec![(header_name.to_owned(), token.to_owned())])
        }
        _other => Ok(Vec::new()),
    }
}
