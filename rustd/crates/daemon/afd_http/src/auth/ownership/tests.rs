#![expect(
    clippy::expect_used,
    reason = "test fixtures and extractor assertions should fail loudly"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use af_core::env::MapEnv;
use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_auth::Plane;
use afd_auth::principal::{Person, PersonCredential, Principal, Runner, Subject};
use afd_auth::scope::{Scope, ScopeSet};
use afd_db::{Db, DbRole, PoolConfig};
use afd_tenant::workspace::Workspaces;
use afd_tenant::workspace::access::{Access, Grant, Role};
use axum::Router;
use axum::body::Body;
use axum::extract::FromRequestParts as _;
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse as _;
use axum::routing::get;
use http::{Method, Request, StatusCode};
use tower::ServiceExt as _;

use super::{
    Acting, OrgContext, Owned, Owner, TenantOwned, WorkspaceContext, authorize_tenant, own_tenant,
};
use crate::auth::{Authenticator, Error as AuthError};
use crate::route::{ConnectorRoute, Scopes};
use crate::services::{Shared, WorkspaceOwnership};

const NOWHERE: &str = "postgres://runner:secret@127.0.0.1:1/agentsfleet";
const ACQUIRE_TIMEOUT_KNOB: &str = "DATABASE_ACQUIRE_TIMEOUT_MS";
const ACQUIRE_TIMEOUT_MS: &str = "50";

const MODE_OWNER: u8 = 0;
const MODE_MEMBER: u8 = 1;
const MODE_ABSENT: u8 = 2;
const MODE_FAULT: u8 = 3;

fn id(suffix: &str) -> Uuid7 {
    Uuid7::parse(&format!("0195b4ba-8d3a-7f13-8abc-{suffix}"))
        .expect("fixture identifier is UUIDv7")
}

fn unreachable_workspaces() -> Workspaces {
    let environment = MapEnv::from_pairs([
        (DbRole::Api.url_knob(), NOWHERE),
        (ACQUIRE_TIMEOUT_KNOB, ACQUIRE_TIMEOUT_MS),
    ]);
    let pool = PoolConfig::resolve(&environment, DbRole::Api)
        .expect("the fixture connection string is well formed");
    Workspaces::new(Db::unreachable(&pool), Entropy::new())
}

#[derive(Debug, Clone)]
struct StubOwnership {
    owned_workspace: Uuid7,
    tenant: Uuid7,
    user: Uuid7,
    mode: Arc<AtomicU8>,
    outage: Workspaces,
}

impl StubOwnership {
    fn new() -> Self {
        Self {
            owned_workspace: id("2b3e1e0c1011"),
            tenant: id("2b3e1e0c1012"),
            user: id("2b3e1e0c1014"),
            mode: Arc::new(AtomicU8::new(MODE_OWNER)),
            outage: unreachable_workspaces(),
        }
    }

    fn set_mode(&self, mode: u8) {
        self.mode.store(mode, Ordering::Release);
    }

    async fn answer(&self, principal: &Principal) -> afd_tenant::Result<Option<Access>> {
        match self.mode.load(Ordering::Acquire) {
            MODE_OWNER => Ok(Some(Access {
                tenant: self.tenant.clone(),
                user: Some(self.user.clone()),
                grant: Grant::Membership(Role::Owner),
            })),
            MODE_MEMBER => Ok(Some(Access {
                tenant: self.tenant.clone(),
                user: Some(self.user.clone()),
                grant: Grant::Membership(Role::Member),
            })),
            MODE_ABSENT => Ok(None),
            _ => self.outage.resolve_tenant(principal).await,
        }
    }
}

impl WorkspaceOwnership for StubOwnership {
    async fn authorize(
        &self,
        principal: &Principal,
        workspace: &Uuid7,
    ) -> afd_tenant::Result<Option<Access>> {
        if self.mode.load(Ordering::Acquire) == MODE_FAULT {
            return self.outage.authorize(principal, workspace).await;
        }
        if workspace != &self.owned_workspace {
            return Ok(None);
        }
        self.answer(principal).await
    }

    async fn tenant_of(&self, principal: &Principal) -> afd_tenant::Result<Option<Uuid7>> {
        Ok(self.answer(principal).await?.map(|a| a.tenant))
    }

    async fn resolve_tenant(&self, principal: &Principal) -> afd_tenant::Result<Option<Access>> {
        self.answer(principal).await
    }

    async fn authorize_tenant(
        &self,
        principal: &Principal,
        tenant: &Uuid7,
    ) -> afd_tenant::Result<Option<Access>> {
        if self.mode.load(Ordering::Acquire) == MODE_FAULT {
            return self.outage.authorize_tenant(principal, tenant).await;
        }
        if tenant != &self.tenant {
            return Ok(None);
        }
        self.answer(principal).await
    }
}

#[derive(Debug)]
struct StubAuth;

impl Authenticator for StubAuth {
    fn authenticate(
        &self,
        _plane: Plane,
        _header: Option<&str>,
    ) -> impl Future<Output = Result<Principal, AuthError>> {
        std::future::ready(Ok(sample_principal()))
    }
}

#[derive(Debug)]
struct StubShared {
    auth: StubAuth,
    workspaces: StubOwnership,
}

impl Shared for StubShared {
    type Auth = StubAuth;
    type Workspaces = StubOwnership;

    fn authenticator(&self) -> &Self::Auth {
        &self.auth
    }

    fn workspaces(&self) -> &Self::Workspaces {
        &self.workspaces
    }

    fn now(&self) -> jiff::Timestamp {
        jiff::Timestamp::constant(1_760_000_000, 0)
    }

    fn pages(&self) -> crate::paging::Pages {
        crate::paging::Pages::default()
    }
}

fn sample_principal() -> Principal {
    Principal::Person(Person::new(
        PersonCredential::SessionToken {
            workspace_scope: None,
        },
        id("2b3e1e0c1012"),
        Subject::new("user_own_tenant_test").expect("valid subject"),
        ScopeSet::from_scopes(&[Scope::ConnectorRead, Scope::ConnectorWrite]),
    ))
}

#[tokio::test]
async fn workspace_context_requires_the_ownership_verdict() {
    let expected = Owned {
        workspace: id("2b3e1e0c1011"),
        tenant: id("2b3e1e0c1012"),
        user: Some(id("2b3e1e0c1014")),
        grant: Grant::Membership(Role::Owner),
    };
    let (mut parts, _body) = Request::new(()).into_parts();
    parts.extensions.insert(expected.clone());
    let extracted = WorkspaceContext::from_request_parts(&mut parts, &())
        .await
        .expect("ownership verdict extracts");
    assert_eq!(extracted.0, expected);

    let (mut missing, _body) = Request::new(()).into_parts();
    let response = WorkspaceContext::from_request_parts(&mut missing, &())
        .await
        .expect_err("a context without its ownership layer fails closed");
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn acting_requires_the_principal_installed_by_the_guard() {
    let principal = Principal::Runner(Runner::new(id("2b3e1e0c1013"), false));
    let (mut parts, _body) = Request::new(()).into_parts();
    parts.extensions.insert(principal.clone());
    let extracted = Acting::from_request_parts(&mut parts, &())
        .await
        .expect("proven principal extracts");
    assert_eq!(extracted.0, principal);

    let (mut missing, _body) = Request::new(()).into_parts();
    let response = Acting::from_request_parts(&mut missing, &())
        .await
        .expect_err("an acting extractor without its guard fails closed");
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn org_context_extracts_verdict_and_fails_closed_when_absent() {
    let expected = TenantOwned {
        tenant: id("2b3e1e0c1012"),
        user: Some(id("2b3e1e0c1014")),
        grant: Grant::Membership(Role::Owner),
    };
    let (mut parts, _body) = Request::new(()).into_parts();
    parts.extensions.insert(expected.clone());
    let extracted = OrgContext::from_request_parts(&mut parts, &())
        .await
        .expect("tenant ownership verdict extracts");
    assert_eq!(extracted.0, expected);

    let (mut missing, _body) = Request::new(()).into_parts();
    let response = OrgContext::from_request_parts(&mut missing, &())
        .await
        .expect_err("OrgContext without own_tenant layer fails closed");
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn own_tenant_handles_workspace_query_roles_and_faults() {
    let ownership = StubOwnership::new();
    let shared = Arc::new(StubShared {
        auth: StubAuth,
        workspaces: ownership.clone(),
    });
    let meta = ConnectorRoute::McpServers.meta();
    let owner = Owner::new(Arc::clone(&shared), meta);
    let app = Router::new()
        .route(
            "/v1/tenants/me/connectors",
            get(async |OrgContext(ctx): OrgContext| ctx.tenant.as_str().to_owned())
                .post(async |OrgContext(ctx): OrgContext| ctx.tenant.as_str().to_owned()),
        )
        .layer(from_fn_with_state(owner, own_tenant::<StubShared>));

    let no_principal = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/tenants/me/connectors")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(no_principal.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let send = |method: Method, uri: &str| {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::empty())
            .expect("request");
        req.extensions_mut().insert(sample_principal());
        app.clone().oneshot(req)
    };

    assert_eq!(
        send(Method::GET, "/v1/tenants/me/connectors?other=1")
            .await
            .expect("resp")
            .status(),
        StatusCode::OK
    );

    let owned_uri = format!(
        "/v1/tenants/me/connectors?workspace_id={}",
        ownership.owned_workspace.as_str()
    );
    let ok_resp = send(Method::GET, &owned_uri).await.expect("resp");
    assert_eq!(ok_resp.status(), StatusCode::OK);
    assert_eq!(
        ok_resp
            .extensions()
            .get::<TenantOwned>()
            .map(|t| t.tenant.clone()),
        Some(ownership.tenant.clone())
    );

    let foreign_uri = format!(
        "/v1/tenants/me/connectors?workspace_id={}",
        id("2b3e1e0c9999").as_str()
    );
    assert_eq!(
        send(Method::GET, &foreign_uri)
            .await
            .expect("resp")
            .status(),
        StatusCode::FORBIDDEN
    );

    for bad in [
        "/v1/tenants/me/connectors?workspace_id=not-a-uuid",
        "/v1/tenants/me/connectors?workspace_id=a&workspace_id=b",
        "/v1/tenants/me/connectors?workspace_id=%FF",
    ] {
        assert_eq!(
            send(Method::GET, bad).await.expect("resp").status(),
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }

    assert_own_tenant_roles_and_faults(&app, &ownership, &owned_uri).await;
}

async fn assert_own_tenant_roles_and_faults(
    app: &Router,
    ownership: &StubOwnership,
    owned_uri: &str,
) {
    let send = |method: Method, uri: &str| {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::empty())
            .expect("request");
        req.extensions_mut().insert(sample_principal());
        app.clone().oneshot(req)
    };

    ownership.set_mode(MODE_MEMBER);
    assert_eq!(
        send(Method::GET, "/v1/tenants/me/connectors")
            .await
            .expect("resp")
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        send(Method::POST, "/v1/tenants/me/connectors")
            .await
            .expect("resp")
            .status(),
        StatusCode::FORBIDDEN
    );

    ownership.set_mode(MODE_ABSENT);
    assert_eq!(
        send(Method::GET, "/v1/tenants/me/connectors")
            .await
            .expect("resp")
            .status(),
        StatusCode::FORBIDDEN
    );

    ownership.set_mode(MODE_FAULT);
    assert_eq!(
        send(Method::GET, "/v1/tenants/me/connectors")
            .await
            .expect("resp")
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        send(Method::GET, owned_uri).await.expect("resp").status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[tokio::test]
async fn authorize_tenant_enforces_membership_role_and_outage() {
    let ownership = StubOwnership::new();
    let shared = StubShared {
        auth: StubAuth,
        workspaces: ownership.clone(),
    };
    let principal = sample_principal();
    let write_scopes = Scopes::Always(&[Scope::ConnectorWrite]);

    let ok = authorize_tenant(
        &shared,
        &principal,
        &ownership.tenant,
        &Method::POST,
        write_scopes,
    )
    .await
    .expect("owner authorized");
    assert_eq!(ok.tenant, ownership.tenant);

    ownership.set_mode(MODE_MEMBER);
    let member_err = authorize_tenant(
        &shared,
        &principal,
        &ownership.tenant,
        &Method::POST,
        write_scopes,
    )
    .await
    .expect_err("member denied write");
    assert_eq!(member_err.into_response().status(), StatusCode::FORBIDDEN);

    ownership.set_mode(MODE_OWNER);
    let foreign_err = authorize_tenant(
        &shared,
        &principal,
        &id("2b3e1e0c9999"),
        &Method::GET,
        Scopes::Always(&[Scope::ConnectorRead]),
    )
    .await
    .expect_err("foreign tenant denied");
    assert_eq!(foreign_err.into_response().status(), StatusCode::FORBIDDEN);

    ownership.set_mode(MODE_FAULT);
    let fault_err = authorize_tenant(
        &shared,
        &principal,
        &ownership.tenant,
        &Method::GET,
        Scopes::Always(&[Scope::ConnectorRead]),
    )
    .await
    .expect_err("outage propagates");
    assert_eq!(
        fault_err.into_response().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[test]
fn require_workspace_scope_withholds_owner_only_writes_from_members() {
    let scopes = Scopes::Always(&[Scope::SecretWrite]);
    assert!(
        super::require_workspace_scope(Grant::Membership(Role::Member), scopes, &Method::POST)
            .err()
            .is_some()
    );
    assert_eq!(
        super::require_workspace_scope(Grant::Membership(Role::Owner), scopes, &Method::POST).ok(),
        Some(())
    );
}
