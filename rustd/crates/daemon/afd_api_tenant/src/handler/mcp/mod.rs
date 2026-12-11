//! Workspace remote HTTP MCP server HTTP adapters.

pub(crate) mod probe;
pub(crate) mod read;
pub(crate) mod write;

use std::borrow::Cow;

use af_core::error_code;
use af_core::id::Uuid7;
use afd_api_wire::mcp::McpServerView;
use afd_connector::mcp::McpServerRecord;
use axum::Json;
use axum::response::{IntoResponse as _, Response};
use http::{StatusCode, header};

use super::Refusal;

pub(crate) const EVENT_READ: &str = "mcp_server_read_failed";
pub(crate) const EVENT_WRITE: &str = "mcp_server_write_failed";
pub(crate) const EVENT_PROBE: &str = "mcp_server_probe_failed";

fn authorize_credential(
    principal: &afd_auth::Principal,
    kind: afd_connector::mcp::AuthKind,
) -> Result<(), Refusal> {
    if kind != afd_connector::mcp::AuthKind::None {
        afd_auth::require_scope(principal, &[afd_auth::Scope::SecretWrite]).map_err(|denied| {
            Refusal::coded(
                denied.code(),
                "Using an MCP vault credential requires secret:write",
            )
        })?;
    }
    Ok(())
}

pub(crate) fn parse_server_id(raw: &str) -> Result<Uuid7, Refusal> {
    Uuid7::parse(raw)
        .map_err(|_invalid| Refusal::malformed("MCP server identifier must be a valid UUIDv7"))
}

pub(crate) fn etag_of(resource_version: i64) -> String {
    format!("\"{resource_version}\"")
}

/// Parses a required strong `If-Match` tag (such as `"3"`) into `resource_version`.
pub(crate) fn parse_if_match(raw: &str) -> Result<i64, Refusal> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .ok_or_else(|| Refusal::malformed("Send one strong If-Match tag"))?;
    let version = stripped
        .parse::<i64>()
        .map_err(|_bad| Refusal::malformed("If-Match tag is not a valid resource version"))?;
    if version < 1 {
        return Err(Refusal::coded(
            error_code::INVALID_REQUEST,
            "If-Match tag is not a valid resource version",
        ));
    }
    Ok(version)
}

pub(crate) fn view_of(record: &McpServerRecord) -> McpServerView<'_> {
    McpServerView {
        id: Cow::Borrowed(record.id.as_str()),
        slug: Cow::Borrowed(&record.slug),
        display_name: Cow::Borrowed(&record.display_name),
        endpoint_url: Cow::Borrowed(&record.endpoint_url),
        auth_kind: Cow::Borrowed(record.auth_kind.as_str()),
        secret_name: record.secret_name.as_deref().map(Cow::Borrowed),
        auth_header: record.auth_header.as_deref().map(Cow::Borrowed),
        enabled: record.enabled,
        cached_tool_count: record.cached_tool_count,
        last_probed_at: record.last_probed_at,
        last_probe_error: record.last_probe_error.as_deref().map(Cow::Borrowed),
        etag: etag_of(record.resource_version),
        created_at: record.created_at,
        updated_at: record.updated_at,
    }
}

pub(crate) fn respond_record(record: &McpServerRecord, status: StatusCode) -> Response {
    let view = view_of(record);
    let etag = view.etag.clone();
    (status, [(header::ETAG, etag)], Json(view)).into_response()
}

#[cfg(test)]
mod tests {
    use afd_auth::principal::{Person, PersonCredential, Principal, Subject};
    use afd_auth::scope::parse_claim;
    use afd_connector::mcp::AuthKind;

    #[test]
    fn credential_backed_servers_require_explicit_vault_authority()
    -> Result<(), Box<dyn std::error::Error>> {
        let tenant = af_core::id::Uuid7::parse("0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b")?;
        let subject = Subject::new("test-user")?;
        for (claim, may_use_vault) in [
            ("connector:write", false),
            ("connector:write secret:write", true),
        ] {
            let person = Principal::Person(Person::new(
                PersonCredential::CliCredential,
                tenant.clone(),
                subject.clone(),
                parse_claim(claim),
            ));
            assert!(
                super::authorize_credential(&person, AuthKind::None).is_ok(),
                "unauthenticated MCP servers require no vault scope"
            );
            for kind in [AuthKind::BearerSecret, AuthKind::HeaderSecret] {
                assert_eq!(
                    super::authorize_credential(&person, kind).is_ok(),
                    may_use_vault
                );
            }
        }
        Ok(())
    }
}
