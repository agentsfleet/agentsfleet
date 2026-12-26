//! Whose workspace this is — the ownership half of authorization.
//!
//! # Why this is a service and not a helper each handler calls
//!
//! A check called by hand at the top of every workspace handler is the shape
//! this crate exists to break: a rule enforced by remembering to call something
//! is a rule with one exception per author. What lives here is the DECISION —
//! one statement, one verdict, no HTTP — and `afd_api` mounts it as a layer in
//! front of every route whose template carries a workspace, so no handler is in
//! a position to forget it.
//!
//! # `Ok(None)` is not `Err`
//!
//! A workspace that is not the caller's answers `Ok(None)`; a pool with nothing
//! to give answers `Err`. Collapsing them would tell a tenant their own
//! workspace had vanished during a Postgres blip, and a dashboard acting on
//! that would show a person their work was gone (RULE ECL). This is the
//! `Result<Option<T>>` convention `core_api` runs on, and the reason it is the
//! convention.

pub mod access;
pub mod accounts;
pub mod crossing;
pub mod directory;
pub mod name;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_auth::principal::{Person, Principal};
use afd_auth::scope::Scope;
use afd_db::Db;

use self::access::{Access, Grant, Role};
use crate::sql::workspace as sql;
use crate::{Result, error};

/// The context an access read's failure reports under.
const CONTEXT_AUTHORIZE: &str = "authorize workspace";

/// Resolves who owns a workspace, and keeps the tenant's directory of them.
///
/// Holds the api-role pool: the ownership read is on the request path of every
/// workspace route, and a request-path read sharing a pool with background
/// work waits behind it. The entropy source is the directory half's — it draws
/// identifiers and generated names at create — and lives here because one
/// value serves both halves of one type.
#[derive(Debug, Clone)]
pub struct Workspaces {
    database: Db,
    entropy: Entropy,
}

impl Workspaces {
    /// A resolver and directory over `database`, drawing from `entropy`.
    #[must_use]
    pub const fn new(database: Db, entropy: Entropy) -> Self {
        Self { database, entropy }
    }

    /// The owning tenant and the caller's grant, when this principal may open
    /// `workspace`.
    ///
    /// # The ordering is load-bearing
    ///
    /// The session token's workspace ceiling is checked BEFORE the statement.
    /// It is a claim already in hand, so a scoped principal reaching for a
    /// workspace outside its ceiling costs no round trip at all — and, more to
    /// the point, cannot reach a datastore on the strength of a claim that
    /// already refuses it.
    ///
    /// # Errors
    /// Reports a datastore that would not answer. A workspace that is not this
    /// caller's is `Ok(None)`, never an error — see the module note.
    pub async fn authorize(
        &self,
        principal: &Principal,
        workspace: &Uuid7,
    ) -> Result<Option<Access>> {
        let Some(person) = principal.person() else {
            // A runner has no tenant authority at all, so the statement could
            // never match. Refused without a round trip rather than by asking a
            // question whose answer is already known.
            return Ok(None);
        };
        if let Some(ceiling) = person.workspace_scope()
            && ceiling != workspace
        {
            return Ok(None);
        }

        if let Some(access) = self.membership(person, workspace).await? {
            return Ok(Some(access));
        }
        self.cross_tenant_override(person, workspace).await
    }

    /// The caller's grant from inside the owning account, when they hold a
    /// membership row (`M265_002` S14).
    async fn membership(&self, person: &Person, workspace: &Uuid7) -> Result<Option<Access>> {
        let mut connection = self.database.acquire().await?;
        // Every person credential requires a local `identity.users` row bound
        // by subject and a matching `identity.memberships` row for the
        // workspace's tenant. A runner never gets here because it is not a `Person`.
        let row: Option<HeldRow> = sqlx::query_as(sql::AUTHORIZE_WORKSPACE)
            .bind(workspace)
            .bind(person.subject().as_str())
            .fetch_optional(connection.as_mut())
            .await
            .map_err(error::query(CONTEXT_AUTHORIZE))?;
        row.map(|row| {
            let (tenant, user, role) = row.parse()?;
            Ok(Access {
                tenant,
                user: Some(user),
                grant: Grant::Membership(role),
            })
        })
        .transpose()
    }

    /// The platform-wide override, for the few principals holding it.
    ///
    /// Engages ONLY after the tenant-scoped check has already denied, and only
    /// for a principal holding the platform-wide workspace scope. This is the
    /// sole path by which one tenant's operator reaches another tenant's
    /// workspace, so every use is recorded before it is honoured — by the
    /// caller that honours it, through [`crossing::audit`], because only that
    /// caller knows the method and an open stream re-asks this on every beat.
    async fn cross_tenant_override(
        &self,
        person: &Person,
        workspace: &Uuid7,
    ) -> Result<Option<Access>> {
        if !person.scopes().contains(Scope::WorkspaceAny) {
            return Ok(None);
        }
        let mut connection = self.database.acquire().await?;
        let tenant: Option<Uuid7> = sqlx::query_scalar(sql::SELECT_WORKSPACE_TENANT)
            .bind(workspace)
            .bind(person.subject().as_str())
            .fetch_optional(connection.as_mut())
            .await
            .map_err(error::query("resolve workspace tenant"))?;
        tenant
            .map(|tenant| {
                Ok(Access {
                    tenant,
                    user: None,
                    grant: Grant::Platform,
                })
            })
            .transpose()
    }

    /// The tenant a subject owns, with no workspace to check against.
    ///
    /// The cold path — creating a workspace, and the tenant-scoped lists that
    /// carry no workspace identifier. Every person credential reads the user
    /// row its subject names joined to an `owner` membership row on
    /// `home_tenant_id`, so `home_tenant_id` never grants access without a
    /// membership (`M265_002` S14).
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    pub async fn tenant_of(&self, principal: &Principal) -> Result<Option<Uuid7>> {
        let Some(person) = principal.person() else {
            return Ok(None);
        };
        let mut connection = self.database.acquire().await?;
        let tenant: Option<Uuid7> = sqlx::query_scalar(sql::SELECT_USER_TENANT_BY_SUBJECT)
            .bind(person.subject().as_str())
            .bind(Role::Owner.wire())
            .fetch_optional(connection.as_mut())
            .await
            .map_err(error::query("resolve subject tenant"))?;
        Ok(tenant)
    }

    /// Resolves the caller's organization membership and role (owner or invited member)
    /// for organization-scoped `/v1/tenants/me/*` routes.
    ///
    /// A credential pinned to one workspace (`workspace_scope`) resolves strictly
    /// through that workspace so it can never escape into another organization.
    ///
    /// # Errors
    /// Reports a datastore that would not answer or an unrecognized role spelling.
    pub async fn resolve_tenant(&self, principal: &Principal) -> Result<Option<Access>> {
        let Some(person) = principal.person() else {
            return Ok(None);
        };
        if let Some(ceiling) = person.workspace_scope() {
            return self.authorize(principal, ceiling).await;
        }
        let mut connection = self.database.acquire().await?;
        let row: Option<HeldRow> = sqlx::query_as(sql::SELECT_USER_TENANT_ACCESS)
            .bind(person.subject().as_str())
            .fetch_optional(connection.as_mut())
            .await
            .map_err(error::query("resolve tenant access"))?;
        row.map(|row| {
            let (tenant, user, role) = row.parse()?;
            Ok(Access {
                tenant,
                user: Some(user),
                grant: Grant::Membership(role),
            })
        })
        .transpose()
    }

    /// Verifies that `principal` holds a membership in `tenant` (or platform-wide override).
    ///
    /// A credential pinned to one workspace (`workspace_scope`) is authorized only
    /// when that workspace belongs to `tenant`. The platform-wide override verifies
    /// both that `tenant` exists and that the operator still holds a local user row.
    ///
    /// # Errors
    /// Reports a datastore that would not answer or an unrecognized role spelling.
    pub async fn authorize_tenant(
        &self,
        principal: &Principal,
        tenant: &Uuid7,
    ) -> Result<Option<Access>> {
        let Some(person) = principal.person() else {
            return Ok(None);
        };
        if let Some(ceiling) = person.workspace_scope() {
            let access = self.authorize(principal, ceiling).await?;
            return Ok(access.filter(|resolved| resolved.tenant == *tenant));
        }
        let mut connection = self.database.acquire().await?;
        let row: Option<HeldRow> = sqlx::query_as(sql::AUTHORIZE_TENANT)
            .bind(tenant)
            .bind(person.subject().as_str())
            .fetch_optional(connection.as_mut())
            .await
            .map_err(error::query("authorize tenant"))?;
        if let Some(row) = row {
            let (tenant, user, role) = row.parse()?;
            return Ok(Some(Access {
                tenant,
                user: Some(user),
                grant: Grant::Membership(role),
            }));
        }
        if person.scopes().contains(Scope::WorkspaceAny) {
            let verified: Option<Uuid7> = sqlx::query_scalar(sql::SELECT_TENANT_OVERRIDE)
                .bind(tenant)
                .bind(person.subject().as_str())
                .fetch_optional(connection.as_mut())
                .await
                .map_err(error::query("resolve tenant override"))?;
            return Ok(verified.map(|tenant| Access {
                tenant,
                user: None,
                grant: Grant::Platform,
            }));
        }
        Ok(None)
    }

    /// Reads the profile row for an authenticated provider `subject`.
    ///
    /// # Errors
    /// [`Error`](crate::Error) with `AUTH_FORBIDDEN` when no `identity.users`
    /// row matches `subject`, or a datastore error when Postgres cannot answer.
    pub async fn user_of(&self, subject: &str) -> Result<UserIdentity> {
        let mut connection = self.database.acquire().await?;
        let row: UserIdentityRow = sqlx::query_as(sql::SELECT_USER_IDENTITY_BY_SUBJECT)
            .bind(subject)
            .bind(Role::Owner.wire())
            .fetch_optional(connection.as_mut())
            .await
            .map_err(error::query("resolve user identity"))?
            .ok_or_else(error::unknown_subject)?;
        Ok(UserIdentity {
            id: row.id,
            tenant: row.tenant_id,
            email: row.email,
            display_name: row.display_name,
            tenant_name: row.tenant_name,
            owns_home_tenant: row.owns_home_tenant,
        })
    }
}

/// The person a proven subject names (`GET /v1/users/me`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserIdentity {
    /// `identity.users.id`.
    pub id: Uuid7,
    /// Home tenant identifier.
    pub tenant: Uuid7,
    /// Account email address.
    pub email: String,
    /// Optional display name.
    pub display_name: Option<String>,
    /// Home tenant display name.
    pub tenant_name: String,
    /// Whether this user holds an `owner` membership on their home tenant.
    pub owns_home_tenant: bool,
}

#[derive(Debug, sqlx::FromRow)]
struct UserIdentityRow {
    id: Uuid7,
    tenant_id: Uuid7,
    email: String,
    display_name: Option<String>,
    tenant_name: String,
    owns_home_tenant: bool,
}

/// The tenant, person id, and role an access row names.
#[derive(Debug, sqlx::FromRow)]
struct HeldRow {
    tenant_id: Uuid7,
    user_id: Uuid7,
    role: String,
}

impl HeldRow {
    /// The tenant, person id, and stored membership role.
    fn parse(self) -> Result<(Uuid7, Uuid7, Role)> {
        let role = Role::parse(&self.role)?;
        Ok((self.tenant_id, self.user_id, role))
    }
}
