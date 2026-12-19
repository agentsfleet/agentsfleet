//! Resolves authentication headers for configured workspace MCP servers
//! through [`af_egress::SignIn`] shapes, enforcing connect-time host binding.

use af_egress::Error;
use guffbolt::tools::outbound::Refused;

use super::refused;
use crate::run::Run;

/// Resolves authentication headers for a configured workspace MCP server.
///
/// Every MCP server secret is read through `af_egress::SignIn::parse` with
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
    let sign_in = load_mcp_sign_in(tool, run, secret_name).await?;
    check_mcp_host(tool, run.run_id, secret_name, &sign_in, admitted_url)?;
    format_mcp_headers(
        tool,
        run.run_id,
        secret_name,
        auth_kind,
        server.auth_header.as_deref(),
        &sign_in,
    )
}

struct ResolvedMcpSignIn {
    host: Option<String>,
    token: Option<String>,
    headers: Vec<(String, String)>,
}

async fn load_mcp_sign_in(
    tool: &str,
    run: &Run<'_>,
    secret_name: &str,
) -> Result<ResolvedMcpSignIn, Refused> {
    let egress = run.egress.lock().await;
    let statics = egress.statics();
    let missing = || {
        refused(
            tool,
            run.run_id,
            &Error::secret_not_found(secret_name, "token"),
        )
    };
    let sign_in = statics
        .sign_in(secret_name)
        .ok_or_else(missing)?
        .map_err(|invalid| {
            let mut err = missing();
            err.detail = format!(
                "Secret '{secret_name}' cannot authenticate MCP server: {}",
                invalid.detail()
            );
            err
        })?;
    Ok(ResolvedMcpSignIn {
        host: sign_in.host().map(str::to_owned),
        token: sign_in.token().map(str::to_owned),
        headers: sign_in.headers(),
    })
}

fn check_mcp_host(
    tool: &str,
    run_id: &str,
    secret_name: &str,
    sign_in: &ResolvedMcpSignIn,
    admitted_url: &str,
) -> Result<(), Refused> {
    let Some(bound_host) = sign_in.host.as_deref() else {
        return Ok(());
    };
    let admitted_host = af_egress::canonical_host(admitted_url);
    if admitted_host.as_deref() != Some(bound_host) {
        return Err(refused(
            tool,
            run_id,
            &Error::credential_host_not_allowed(
                secret_name,
                admitted_host.as_deref().unwrap_or_default(),
            ),
        ));
    }
    Ok(())
}

fn format_mcp_headers(
    tool: &str,
    run_id: &str,
    secret_name: &str,
    auth_kind: &str,
    auth_header: Option<&str>,
    sign_in: &ResolvedMcpSignIn,
) -> Result<Vec<(String, String)>, Refused> {
    match auth_kind {
        "bearer_secret" => Ok(sign_in.headers.clone()),
        "header_secret" => {
            let token = sign_in.token.as_deref().ok_or_else(|| {
                refused(tool, run_id, &Error::secret_not_found(secret_name, "token"))
            })?;
            let header_name = auth_header.unwrap_or("x-api-key");
            Ok(vec![(header_name.to_owned(), token.to_owned())])
        }
        _other => Ok(Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::{ResolvedMcpSignIn, format_mcp_headers};

    #[test]
    fn header_secret_requires_a_token_sign_in() {
        let missing = ResolvedMcpSignIn {
            host: None,
            token: None,
            headers: vec![("x-api-key".to_owned(), "k".to_owned())],
        };
        let err = format_mcp_headers("mcp", "run-1", "my-mcp", "header_secret", None, &missing);
        assert!(err.err().is_some());
    }
}
