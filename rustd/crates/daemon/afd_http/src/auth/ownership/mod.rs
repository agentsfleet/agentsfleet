//! Is this HTTP resource yours — the ownership half of authorization.
//!
//! # Why ownership is a layer
//!
//! Left to the handlers, ownership is a call each workspace handler makes at
//! its top, by hand, before touching a row. A handler that forgets it is a
//! cross-tenant read, and nothing fails — no test, no type, no table row says
//! the call should have been there.
//!
//! Here it is a LAYER, mounted from [`Ownership`] which is derived from the
//! route's own template. A handler cannot forget it, because a handler is not
//! what performs it; and a route cannot opt out of it, because nothing about
//! the route says whether it wants it — the path says whether it needs it.
//!
//! # It composes with the capability gate rather than replacing it
//!
//! Two independent questions, in this order: [`super::guard::prove`] asks what
//! the caller MAY do, and this asks whose the object IS. Neither implies the
//! other — `fleet:admin` over your own workspace says nothing about mine — and
//! Milestone Invariant 1 is that both are answered on every workspace route by
//! the shared layer rather than by handler code.
//!
//! Ownership is checked SECOND, and that ordering is load-bearing: it costs a
//! datastore round trip, and a caller with no capability at all should not be
//! able to make this daemon run a statement for them.

use std::sync::Arc;

use af_core::error_code::{self, ErrorCode};
use af_core::id::Uuid7;
use afd_auth::principal::Principal;
use afd_tenant::workspace::access::{Access, Grant};
use afd_tenant::workspace::crossing;
use axum::RequestExt as _;
use axum::extract::{RawPathParams, Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse as _, Response};

use crate::envelope::ProblemResponse;
use crate::request_id::RequestId;
use crate::route::{RouteMeta, Scopes, WORKSPACE_PARAMETER};
use crate::services::{Shared, WorkspaceOwnership as _};

/// The refusal a caller reads for a workspace that is not theirs.
///
/// `Workspace access denied` under `UZ-AUTH-001`: a 403, not a 404, and the
/// SAME answer for a workspace that belongs to somebody else and one that does
/// not exist. The status is a requirement rather than a preference — a
/// dashboard branches on it — and the collapse is what keeps the endpoint from
/// being an oracle for which workspace identifiers are real.
pub const DETAIL_NOT_YOURS: &str = "Workspace access denied";

/// The refusal for a path segment that is not an identifier.
const DETAIL_MALFORMED: &str = "workspace_id must be a valid UUIDv7";

/// The refusal a member reads on a route only the account owner may use.
///
/// Names who CAN act, because that is the member's next step: ask the owner.
const DETAIL_OWNER_ONLY: &str = "Only the account owner can do this";

/// The workspace this request acts in, its owning tenant, and the membership
/// facts resolved by the ownership layer (`M265_002` S14 / I12).
///
/// Inserted by the layer and read back by handlers through
/// [`crate::auth::WorkspaceContext`]. Carrying tenant, optional user id, and
/// grant avoids re-running identity membership queries inside read handlers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owned {
    /// The workspace named in the path, parsed.
    pub workspace: Uuid7,
    /// The tenant the authorizing statement resolved.
    pub tenant: Uuid7,
    /// The member's `identity.users.id`, or `None` on a platform-wide crossing.
    pub user: Option<Uuid7>,
    /// How the caller holds access to the workspace.
    pub grant: Grant,
}

/// The organization this request acts in, and the caller's membership facts
/// resolved by the organization ownership layer ([`own_tenant`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenantOwned {
    /// The organization resolved for this request.
    pub tenant: Uuid7,
    /// The member's `identity.users.id`, or `None` on a platform-wide crossing.
    pub user: Option<Uuid7>,
    /// How the caller holds access to the organization.
    pub grant: Grant,
}

/// Everything the ownership layer holds, resolved once when a route is mounted.
#[derive(Debug)]
pub struct Owner<D> {
    services: Arc<D>,
    template: &'static str,
    /// The route's capability requirement, read again here for the role gate.
    scopes: Scopes,
}

impl<D> Owner<D> {
    /// The layer state for the route `meta` describes.
    pub const fn new(services: Arc<D>, meta: RouteMeta) -> Self {
        Self {
            services,
            template: meta.template,
            scopes: meta.scopes,
        }
    }
}

// Hand-written for the reason [`super::guard::Gate`]'s is: `#[derive(Clone)]`
// would demand `D: Clone`, and `D` is behind an `Arc` precisely so it need not be.
impl<D> Clone for Owner<D> {
    fn clone(&self) -> Self {
        Self {
            services: Arc::clone(&self.services),
            template: self.template,
            scopes: self.scopes,
        }
    }
}

/// Refuses a workspace the caller does not own, or lets the handler run.
///
/// Mounted over exactly the routes whose [`crate::route::Ownership`] is
/// checked, so there is no "unowned" arm here to get wrong.
pub async fn own<D: Shared>(
    State(owner): State<Owner<D>>,
    mut request: Request,
    next: Next,
) -> Response {
    let Some(raw) = workspace_of(&mut request).await else {
        // The layer is mounted from a template that CONTAINS the parameter, so
        // a matched request always carries it. Reachable only through a router
        // assembled by hand — and the honest answer then is that this daemon
        // did not look, not that the workspace is missing.
        return refuse(
            error_code::INTERNAL_OPERATION_FAILED,
            DETAIL_MALFORMED,
            &owner,
            "workspace_parameter_absent",
        );
    };
    let Ok(workspace) = Uuid7::parse(&raw) else {
        // Refused BEFORE the plane is asked, so the `::uuid` cast in the
        // statement can never be the thing that fails and every error from
        // below is a genuine datastore fault.
        return refuse(
            error_code::UUIDV7_INVALID_ID_SHAPE,
            DETAIL_MALFORMED,
            &owner,
            "workspace_id_malformed",
        );
    };
    // Proven by the guard layer in front of this one, which is why there is no
    // authentication arm here: a route with an ownership check is a bearer
    // route, and the two layers are mounted from the same table row.
    let Some(principal) = request.extensions().get::<Principal>().cloned() else {
        return refuse(
            error_code::INTERNAL_OPERATION_FAILED,
            DETAIL_NOT_YOURS,
            &owner,
            "ownership_layer_without_guard",
        );
    };
    authorize(&owner, request, next, &principal, workspace).await
}

/// Authorizes `principal` on `workspace` for routes whose workspace id arrives
/// outside the URL path (such as OAuth callbacks carrying a signed state).
///
/// Enforces workspace membership, records the cross-tenant audit event, and
/// applies `OWNER_ONLY` scope withholding identically to [`own`].
///
/// # Errors
/// Returns `403 UZ-AUTH-001` when the workspace is not owned, `403 UZ-AUTH-026`
/// when a member attempts an owner-only capability, or `503`/`500` on datastore fault.
pub async fn authorize_workspace<D: Shared>(
    services: &D,
    principal: &Principal,
    workspace: &Uuid7,
    method: &http::Method,
    scopes: Scopes,
) -> Result<Owned, crate::handler::Refusal> {
    let access = services
        .workspaces()
        .authorize(principal, workspace)
        .await
        .map_err(crate::handler::Refusal::at("workspace_authorize_failed"))?
        .ok_or_else(|| {
            crate::handler::Refusal::coded(error_code::AUTH_FORBIDDEN, DETAIL_NOT_YOURS)
        })?;
    crossing::audit(principal, &access, workspace, method.as_str());
    let Access {
        tenant,
        user,
        grant,
    } = access;
    require_workspace_scope(grant, scopes, method)?;
    Ok(Owned {
        workspace: workspace.clone(),
        tenant,
        user,
        grant,
    })
}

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

pub(super) fn require_workspace_scope(
    grant: Grant,
    scopes: Scopes,
    method: &http::Method,
) -> Result<(), crate::handler::Refusal> {
    if role::withholds(grant, scopes.required(method)) {
        return Err(crate::handler::Refusal::coded(
            error_code::AUTH_OWNER_ONLY,
            DETAIL_OWNER_ONLY,
        ));
    }
    Ok(())
}

async fn authorize<D: Shared>(
    owner: &Owner<D>,
    request: Request,
    next: Next,
    principal: &Principal,
    workspace: Uuid7,
) -> Response {
    match owner
        .services
        .workspaces()
        .authorize(principal, &workspace)
        .await
    {
        Ok(Some(access)) => serve_owned(owner, request, next, principal, workspace, access).await,
        // A workspace that is not this caller's, and one that does not exist,
        // are ONE answer — see [`DETAIL_NOT_YOURS`].
        Ok(None) => refuse(
            error_code::AUTH_FORBIDDEN,
            DETAIL_NOT_YOURS,
            owner,
            "workspace_not_owned",
        ),
        // A datastore that would not answer is NOT a denial. Answering "not
        // yours" for a pool timeout would tell a tenant their own workspace had
        // vanished, and a client acting on that would be acting on an outage.
        Err(error) => crate::handler::refuse(&error, "workspace_authorize_failed"),
    }
}

/// Serves a request the caller's grant on `workspace` covers, recording the
/// crossing first and the verdict on both the request and the response.
async fn serve_owned<D: Send + Sync>(
    owner: &Owner<D>,
    mut request: Request,
    next: Next,
    principal: &Principal,
    workspace: Uuid7,
    access: Access,
) -> Response {
    // Recorded before anything below can honour it, with the method
    // only this layer sees: a crossing that ran and left no record is
    // the cross-tenant read this layer exists to stop.
    crossing::audit(principal, &access, &workspace, request.method().as_str());
    let Access {
        tenant,
        user,
        grant,
    } = access;
    // Checked here rather than in a handler for the reason the whole
    // layer is: a secret-writing route mounted tomorrow is withheld
    // from members without its author remembering to ask.
    if role::withholds(grant, owner.scopes.required(request.method())) {
        return refuse(
            error_code::AUTH_OWNER_ONLY,
            DETAIL_OWNER_ONLY,
            owner,
            "workspace_owner_only",
        );
    }
    let verdict = Owned {
        workspace,
        tenant,
        user,
        grant,
    };
    request.extensions_mut().insert(verdict.clone());
    let mut response = next.run(request).await;
    // Onto the response too, for the reporting layer outside this one:
    // a request extension travels inward only, and a refusal written
    // beneath here belongs to a workspace somebody can filter on.
    response.extensions_mut().insert(verdict);
    response
}

/// The `{workspace_id}` segment of the matched path.
///
/// Read from axum's own path parameters rather than by splitting the URI: the
/// router already matched the template and knows which segment is which, and a
/// hand-rolled split is how a route with a differently-shaped prefix ends up
/// authorizing the wrong segment.
///
/// Through [`RequestExt::extract_parts`] and not `extensions().get()`. The
/// difference is not stylistic: axum keeps matched segments in a PRIVATE
/// extension and builds [`RawPathParams`] from it in `FromRequestParts`, so
/// reaching into extensions for the public type finds nothing, every time. This
/// layer answered a 500 on every request until the first route that uses it was
/// mounted — nothing had exercised it before, because the whole workspace
/// family was tabled and unserved.
async fn workspace_of(request: &mut Request) -> Option<String> {
    let parameters = request.extract_parts::<RawPathParams>().await.ok()?;
    let name = WORKSPACE_PARAMETER.trim_matches(['{', '}']);
    parameters
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.to_owned())
}

/// Writes a refusal, and logs it against the same request id the caller sees.
fn refuse<D>(
    code: ErrorCode,
    detail: &'static str,
    owner: &Owner<D>,
    event: &'static str,
) -> Response {
    let request_id = RequestId::current();
    // Hoisted out of the macro: `tracing`'s `log` bridge compiles a second copy
    // of every field expression, and llvm-cov scores the copy that never runs.
    let code_field = code.as_str();
    let request_id_field = request_id.as_str();
    let template = owner.template;
    // `debug`, not `warn`: a refused cross-tenant read is the boundary working.
    // At `warn`, anybody probing identifiers would be the loudest thing in an
    // operator's log. The template rather than the path, because a real path
    // carries the identifier that was probed.
    {
        let (error_code, request_id, route) = (&code_field, &request_id_field, &template);
        tracing::debug!(error_code, request_id, route, event);
    };
    ProblemResponse::new(code, detail, request_id).into_response()
}

mod extract;
mod role;

pub use self::extract::{Acting, OrgContext, WorkspaceContext};

#[cfg(test)]
mod tests;
