//! Deciding whose workspace a request is acting in: the one tenant seam the
//! shared ownership guard asks, so every plane reaches it.

use af_core::id::Uuid7;
use afd_auth::principal::Principal;
use afd_tenant::workspace::access::Access;

/// Deciding whose workspace a request is acting in.
///
/// One method, because ownership is one question. It is a TRAIT rather than a
/// concrete call for the reason every other seam here is: the router suites
/// prove the refusal matrix in front of the handlers, and a matrix that needed
/// a live Postgres to prove would not be proven.
pub trait WorkspaceOwnership: Send + Sync + std::fmt::Debug + 'static {
    /// The tenant owning `workspace`, when this principal's tenant does.
    ///
    /// `Ok(None)` is a DENIAL and `Err` is an outage, and the two must never
    /// collapse: answering "not yours" for a pool timeout would tell a tenant
    /// their own workspace had vanished (RULE ECL).
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    fn authorize(
        &self,
        principal: &Principal,
        workspace: &Uuid7,
    ) -> impl Future<Output = afd_tenant::Result<Option<Access>>> + Send;

    /// The tenant a principal resolves to with no workspace to check against.
    ///
    /// The cold path the tenant plane's own routes take: `/v1/api-keys` acts on
    /// whatever the credential resolved to, so there is no identifier to
    /// authorize and this is what says which rows are in scope.
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    fn tenant_of(
        &self,
        principal: &Principal,
    ) -> impl Future<Output = afd_tenant::Result<Option<Uuid7>>> + Send;

    /// Resolves the caller's organization membership and role (owner or member)
    /// for organization-scoped routes (`/v1/tenants/me/apps*`, `/mcp-servers*`).
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    fn resolve_tenant(
        &self,
        principal: &Principal,
    ) -> impl Future<Output = afd_tenant::Result<Option<Access>>> + Send;

    /// Authorizes `principal` against an explicit organization `tenant` (such as
    /// a signed OAuth callback state).
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    fn authorize_tenant(
        &self,
        principal: &Principal,
        tenant: &Uuid7,
    ) -> impl Future<Output = afd_tenant::Result<Option<Access>>> + Send;
}

/// The production resolver answers it directly.
impl WorkspaceOwnership for afd_tenant::workspace::Workspaces {
    fn authorize(
        &self,
        principal: &Principal,
        workspace: &Uuid7,
    ) -> impl Future<Output = afd_tenant::Result<Option<Access>>> + Send {
        Self::authorize(self, principal, workspace)
    }

    fn tenant_of(
        &self,
        principal: &Principal,
    ) -> impl Future<Output = afd_tenant::Result<Option<Uuid7>>> + Send {
        Self::tenant_of(self, principal)
    }

    fn resolve_tenant(
        &self,
        principal: &Principal,
    ) -> impl Future<Output = afd_tenant::Result<Option<Access>>> + Send {
        Self::resolve_tenant(self, principal)
    }

    fn authorize_tenant(
        &self,
        principal: &Principal,
        tenant: &Uuid7,
    ) -> impl Future<Output = afd_tenant::Result<Option<Access>>> + Send {
        Self::authorize_tenant(self, principal, tenant)
    }
}

#[cfg(test)]
mod tests {
    use super::WorkspaceOwnership;
    use af_core::env::MapEnv;
    use af_core::id::Uuid7;
    use af_crypto::entropy::Entropy;
    use afd_auth::principal::{Person, PersonCredential, Principal, Subject};
    use afd_auth::scope::ScopeSet;
    use afd_db::{Db, DbRole, PoolConfig};
    use afd_tenant::workspace::Workspaces;

    const NOWHERE: &str = "postgres://runner:secret@127.0.0.1:1/agentsfleet";

    fn refusing_workspaces() -> Workspaces {
        let env = MapEnv::from_pairs([
            (DbRole::Api.url_knob(), NOWHERE),
            ("DATABASE_ACQUIRE_TIMEOUT_MS", "50"),
        ]);
        let pool = PoolConfig::resolve(&env, DbRole::Api).unwrap_or_else(|_| unreachable!());
        Workspaces::new(Db::unreachable(&pool), Entropy::new())
    }

    #[tokio::test]
    async fn production_workspace_ownership_delegates_tenant_resolution_and_authorization() {
        let workspaces = refusing_workspaces();
        let tenant =
            Uuid7::parse("0199a801-1000-7000-8000-000000000001").unwrap_or_else(|_| unreachable!());
        let subject = Subject::new("user_delegation").unwrap_or_else(|_| unreachable!());
        let principal = Principal::Person(Person::new(
            PersonCredential::SessionToken {
                workspace_scope: None,
            },
            tenant.clone(),
            subject,
            ScopeSet::EMPTY,
        ));
        assert_eq!(
            WorkspaceOwnership::resolve_tenant(&workspaces, &principal)
                .await
                .err()
                .map(|err| err.code()),
            Some(af_core::error_code::INTERNAL_DB_UNAVAILABLE)
        );
        assert_eq!(
            WorkspaceOwnership::authorize_tenant(&workspaces, &principal, &tenant)
                .await
                .err()
                .map(|err| err.code()),
            Some(af_core::error_code::INTERNAL_DB_UNAVAILABLE)
        );
    }
}
