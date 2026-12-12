//! The tenant's own HTTP seams: workspace directory, user profiles, and provider-owned API keys.

use af_core::id::Uuid7;
use af_core::paging::Page;
use afd_auth::principal::{Person, Subject};
use afd_tenant::apikey::{
    ApiKeySort, Deactivation, KeyId, Listing, MintRequest, Revealed, Revoked,
};
use afd_tenant::workspace::UserIdentity;
use afd_tenant::workspace::accounts::Accounts;
use afd_tenant::workspace::directory::{After, Created, WorkspacePage};
use afd_tenant::workspace::name::Chosen;
use jiff::Timestamp;

/// The tenant's workspace directory and caller identity profile lookup.
pub trait TenantWorkspaces: Send + Sync + std::fmt::Debug + 'static {
    /// Resolves a proven subject to their `identity.users` profile row.
    ///
    /// # Errors
    /// Refuses a subject with no user row, or reports a datastore outage.
    fn user_of(
        &self,
        subject: &str,
    ) -> impl Future<Output = afd_tenant::Result<UserIdentity>> + Send;

    /// The accounts a person holds, with their role in each.
    ///
    /// # Errors
    /// Reports a datastore that would not answer, and a stored value this
    /// daemon cannot read.
    fn accounts_of(
        &self,
        person: &Person,
    ) -> impl Future<Output = afd_tenant::Result<Option<Accounts>>> + Send;

    /// One page of the workspaces across `tenants`, oldest first.
    ///
    /// # Errors
    /// Reports a datastore that would not answer, and a row this daemon
    /// cannot read.
    fn page(
        &self,
        tenants: &[&Uuid7],
        filter: Option<&str>,
        after: Option<&After>,
        limit: u32,
    ) -> impl Future<Output = afd_tenant::Result<WorkspacePage>> + Send;

    /// Creates one workspace, naming it when the caller did not.
    ///
    /// # Errors
    /// Refuses a session whose tenant has no row behind it and a chosen name
    /// this tenant already uses; reports a host that cannot draw entropy and
    /// a datastore that would not answer.
    fn create(
        &self,
        tenant: &Uuid7,
        chosen: Option<Chosen>,
        now: Timestamp,
    ) -> impl Future<Output = afd_tenant::Result<Created>> + Send;
}

impl TenantWorkspaces for afd_tenant::workspace::Workspaces {
    fn user_of(
        &self,
        subject: &str,
    ) -> impl Future<Output = afd_tenant::Result<UserIdentity>> + Send {
        Self::user_of(self, subject)
    }

    fn accounts_of(
        &self,
        person: &Person,
    ) -> impl Future<Output = afd_tenant::Result<Option<Accounts>>> + Send {
        Self::accounts_of(self, person)
    }

    fn page(
        &self,
        tenants: &[&Uuid7],
        filter: Option<&str>,
        after: Option<&After>,
        limit: u32,
    ) -> impl Future<Output = afd_tenant::Result<WorkspacePage>> + Send {
        Self::page(self, tenants, filter, after, limit)
    }

    fn create(
        &self,
        tenant: &Uuid7,
        chosen: Option<Chosen>,
        now: Timestamp,
    ) -> impl Future<Output = afd_tenant::Result<Created>> + Send {
        Self::create(self, tenant, chosen, now)
    }
}

/// Managing a user's provider-owned (`ak_...`) API keys.
///
/// Every method takes already-validated values (`KeyName`, `KeyId`,
/// `Deactivation`, `Subject`). Concrete adapters live in the composition root
/// (`ClerkApiKeys` in production, in-memory store in tests).
pub trait TenantKeys: Send + Sync + std::fmt::Debug + 'static {
    /// Creates one key at the identity provider, revealing its plaintext once.
    ///
    /// # Errors
    /// Refuses a duplicate key name or reports a provider outage.
    fn mint(
        &self,
        request: &MintRequest<'_>,
        now: Timestamp,
    ) -> impl Future<Output = afd_tenant::Result<Revealed>> + Send;

    /// One sorted, cursor-paginated page of `subject`'s API keys.
    ///
    /// # Errors
    /// Refuses a malformed cursor or reports a provider outage.
    fn list(
        &self,
        subject: &Subject,
        page: &Page<ApiKeySort>,
    ) -> impl Future<Output = afd_tenant::Result<Listing>> + Send;

    /// Revokes one key owned by `subject` and evicts it from verification cache.
    ///
    /// # Errors
    /// Refuses an unknown key, an already-revoked key, or reports an outage.
    fn revoke(
        &self,
        subject: &Subject,
        key: KeyId<'_>,
        intent: Deactivation,
    ) -> impl Future<Output = afd_tenant::Result<Revoked>> + Send;

    /// Deletes one already-revoked key owned by `subject`.
    ///
    /// # Errors
    /// Refuses an unknown key, an active key, or reports an outage.
    fn delete(
        &self,
        subject: &Subject,
        key: KeyId<'_>,
    ) -> impl Future<Output = afd_tenant::Result<()>> + Send;
}
