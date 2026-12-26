//! Organization-level ownership middleware (`Ownership::CurrentTenant`).

use af_core::error_code;
use af_core::id::Uuid7;
use afd_auth::principal::Principal;
use afd_tenant::workspace::access::Access;
use afd_tenant::workspace::crossing;
use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;

use super::{
    DETAIL_MALFORMED, DETAIL_NOT_YOURS, DETAIL_OWNER_ONLY, Owner, TenantOwned, refuse,
    require_workspace_scope, role,
};
use crate::route::Scopes;
use crate::services::{Shared, WorkspaceOwnership as _};

/// Authorizes `principal` on `tenant` for routes whose organization identifier
/// arrives outside the URL path (such as OAuth callbacks carrying a signed state).
///
/// Enforces organization membership and applies `OWNER_ONLY` scope withholding
/// identically to [`own_tenant`].
///
/// # Errors
/// Returns `403 UZ-AUTH-001` when the organization is not owned, `403 UZ-AUTH-026`
/// when a member attempts an owner-only capability, or `503`/`500` on datastore fault.
pub async fn authorize_tenant<D: Shared>(
    services: &D,
    principal: &Principal,
    tenant: &Uuid7,
    method: &http::Method,
    scopes: Scopes,
) -> Result<TenantOwned, crate::handler::Refusal> {
    let access = services
        .workspaces()
        .authorize_tenant(principal, tenant)
        .await
        .map_err(crate::handler::Refusal::at("tenant_authorize_failed"))?
        .ok_or_else(|| {
            crate::handler::Refusal::coded(error_code::AUTH_FORBIDDEN, DETAIL_NOT_YOURS)
        })?;
    crossing::audit(principal, &access, tenant, method.as_str());
    let Access {
        tenant,
        user,
        grant,
    } = access;
    require_workspace_scope(grant, scopes, method)?;
    Ok(TenantOwned {
        tenant,
        user,
        grant,
    })
}

/// Resolves the caller's organization for [`crate::route::Ownership::CurrentTenant`]
/// routes (`/v1/tenants/me/connectors*`, `/v1/tenants/me/mcp-servers*`) and
/// enforces owner-only write rules.
///
/// When `?workspace_id=<uuidv7>` is present in the query string, membership is
/// authorized against that workspace so multi-organization users operate on the
/// organization owning their active workspace without cross-tenant leakage.
pub async fn own_tenant<D: Shared>(
    State(owner): State<Owner<D>>,
    request: Request,
    next: Next,
) -> Response {
    let Some(principal) = request.extensions().get::<Principal>().cloned() else {
        return refuse(
            error_code::INTERNAL_OPERATION_FAILED,
            DETAIL_NOT_YOURS,
            &owner,
            "ownership_layer_without_guard",
        );
    };
    let access = match workspace_query_of(request.uri().query()) {
        WorkspaceQuery::Invalid => {
            return refuse(
                error_code::UUIDV7_INVALID_ID_SHAPE,
                DETAIL_MALFORMED,
                &owner,
                "workspace_id_malformed",
            );
        }
        WorkspaceQuery::Present(raw) => {
            let Ok(workspace) = Uuid7::parse(&raw) else {
                return refuse(
                    error_code::UUIDV7_INVALID_ID_SHAPE,
                    DETAIL_MALFORMED,
                    &owner,
                    "workspace_id_malformed",
                );
            };
            match owner
                .services
                .workspaces()
                .authorize(&principal, &workspace)
                .await
            {
                Ok(Some(access)) => {
                    crossing::audit(&principal, &access, &workspace, request.method().as_str());
                    access
                }
                Ok(None) => {
                    return refuse(
                        error_code::AUTH_FORBIDDEN,
                        DETAIL_NOT_YOURS,
                        &owner,
                        "workspace_not_owned",
                    );
                }
                Err(error) => {
                    return crate::handler::refuse(&error, "workspace_authorize_failed");
                }
            }
        }
        WorkspaceQuery::Absent => {
            match owner.services.workspaces().resolve_tenant(&principal).await {
                Ok(Some(access)) => {
                    crossing::audit(
                        &principal,
                        &access,
                        &access.tenant,
                        request.method().as_str(),
                    );
                    access
                }
                Ok(None) => {
                    return refuse(
                        error_code::AUTH_FORBIDDEN,
                        DETAIL_NOT_YOURS,
                        &owner,
                        "tenant_not_found",
                    );
                }
                Err(error) => {
                    return crate::handler::refuse(&error, "tenant_resolve_failed");
                }
            }
        }
    };
    serve_tenant(&owner, request, next, access).await
}

async fn serve_tenant<D: Send + Sync>(
    owner: &Owner<D>,
    mut request: Request,
    next: Next,
    access: Access,
) -> Response {
    let Access {
        tenant,
        user,
        grant,
    } = access;
    if role::withholds(grant, owner.scopes.required(request.method())) {
        return refuse(
            error_code::AUTH_OWNER_ONLY,
            DETAIL_OWNER_ONLY,
            owner,
            "tenant_owner_only",
        );
    }
    let verdict = TenantOwned {
        tenant,
        user,
        grant,
    };
    request.extensions_mut().insert(verdict.clone());
    let mut response = next.run(request).await;
    response.extensions_mut().insert(verdict);
    response
}

enum WorkspaceQuery {
    Absent,
    Present(String),
    Invalid,
}

fn workspace_query_of(query: Option<&str>) -> WorkspaceQuery {
    let Some(query) = query else {
        return WorkspaceQuery::Absent;
    };
    let mut found: Option<String> = None;
    for pair in query.split('&').filter(|segment| !segment.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if key != "workspace_id" {
            continue;
        }
        if found.is_some() {
            return WorkspaceQuery::Invalid;
        }
        let Ok(decoded) = percent_encoding::percent_decode_str(value).decode_utf8() else {
            return WorkspaceQuery::Invalid;
        };
        found = Some(decoded.into_owned());
    }
    found.map_or(WorkspaceQuery::Absent, WorkspaceQuery::Present)
}
