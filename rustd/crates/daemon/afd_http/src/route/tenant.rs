//! Tenant-scoped self-service: identity, billing, credentials, and models.
//!
//! The family is what a caller manages or reads FOR ITSELF, which is why
//! `/v1/models` and `/v1/users/me` sit here beside the
//! `/v1/tenants/me/*` rows — the grouping is the scope a request is keyed by,
//! never a shared path prefix.

use afd_auth::Scope;

use super::{Guard, NONE, RouteClass, RouteMeta, Scopes, Verb};

const BILLING_READ: &[Scope] = &[Scope::BillingRead];
const FLEET_READ: &[Scope] = &[Scope::FleetRead];
const WORKSPACE_ADMIN: &[Scope] = &[Scope::WorkspaceAdmin];
const SECRET_READ: &[Scope] = &[Scope::SecretRead];
const SECRET_WRITE: &[Scope] = &[Scope::SecretWrite];
const APIKEY_READ: &[Scope] = &[Scope::ApikeyRead];
const APIKEY_WRITE: &[Scope] = &[Scope::ApikeyWrite];
const APIKEY_ADMIN: &[Scope] = &[Scope::ApikeyAdmin];

/// What a tenant manages for itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TenantRoute {
    /// The priced model catalogue. Global, non-secret data.
    ModelLibrary,
    /// Create a workspace.
    CreateWorkspace,
    /// The tenant's billing snapshot.
    Billing,
    /// Credit-pool charges, as the Usage tab renders them.
    BillingCharges,
    /// Complete-period settled usage reporting.
    BillingReport,
    /// One activity's charges: removed, and answers `410 Gone` so a client
    /// learns the removal is permanent rather than a routing fault.
    BillingActivityCharges,
    /// The tenant's workspaces.
    Workspaces,
    /// The tenant's LLM provider configuration, which holds a credential.
    Provider,
    /// The tenant's own model registry.
    ModelEntries,
    /// One registry entry.
    ModelEntry,
    /// Account API keys (`ak_...`, managed by the identity provider).
    ApiKeys,
    /// One API key.
    ApiKey,
    /// The calling person's own identity.
    CurrentUser,
    /// Invites into the caller's own account.
    Invites,
    /// One invite into the caller's own account.
    Invite,
    /// Sending one invite's email again.
    InviteEmail,
    /// The people in the caller's own account.
    Members,
    /// One member of the caller's own account.
    Member,
    /// Invites waiting for the caller's address, from any account.
    InvitesForMe,
    /// Accepting one of them.
    InviteAcceptance,
}

impl TenantRoute {
    /// Every tenant route.
    pub const ALL: &'static [Self] = &[
        Self::ModelLibrary,
        Self::CreateWorkspace,
        Self::Billing,
        Self::BillingCharges,
        Self::BillingReport,
        Self::BillingActivityCharges,
        Self::Workspaces,
        Self::Provider,
        Self::ModelEntries,
        Self::ModelEntry,
        Self::ApiKeys,
        Self::ApiKey,
        Self::CurrentUser,
        Self::Invites,
        Self::Invite,
        Self::InviteEmail,
        Self::Members,
        Self::Member,
        Self::InvitesForMe,
        Self::InviteAcceptance,
    ];

    /// The verbs this route identity serves.
    ///
    /// `Provider` is the one three-verb row in the family: a tenant reads its
    /// selection, replaces it whole, or resets to the platform default, and
    /// the reset is a `DELETE` because what it removes is the tenant's own
    /// choice rather than the credential behind it.
    ///
    #[must_use]
    pub const fn verbs(self) -> &'static [Verb] {
        match self {
            Self::Billing
            | Self::BillingCharges
            | Self::BillingReport
            | Self::BillingActivityCharges
            | Self::Workspaces
            | Self::ModelLibrary
            | Self::CurrentUser
            | Self::Members
            | Self::InvitesForMe => &[Verb::Get],
            Self::CreateWorkspace | Self::InviteEmail | Self::InviteAcceptance => &[Verb::Post],
            Self::Invite | Self::Member => &[Verb::Delete],
            Self::ApiKeys | Self::ModelEntries | Self::Invites => &[Verb::Get, Verb::Post],
            Self::ApiKey | Self::ModelEntry => &[Verb::Patch, Verb::Delete],
            Self::Provider => &[Verb::Get, Verb::Put, Verb::Delete],
        }
    }

    /// The provider and model-registry rows take SECRET scopes rather than
    /// MODEL ones because both reference vault material: what they expose is a
    /// credential, whatever the row is called.
    ///
    /// API-key lifecycle routes require `Guard::Person` (checked on principal
    /// mode) so an API key cannot mint or revoke sibling keys; each user manages
    /// their own Clerk API keys under their live account scopes. The identity
    /// read (`CurrentUser`) carries no required scope because there is no
    /// capability a person can be short for reading their own profile.
    #[must_use]
    pub const fn meta(self) -> RouteMeta {
        let (template, scopes) = match self {
            Self::ModelLibrary => ("/v1/models", Scopes::Always(NONE)),
            Self::CreateWorkspace => ("/v1/workspaces", Scopes::Always(WORKSPACE_ADMIN)),
            Self::Billing => ("/v1/tenants/me/billing", Scopes::Always(BILLING_READ)),
            Self::BillingCharges => (
                "/v1/tenants/me/billing/charges",
                Scopes::Always(BILLING_READ),
            ),
            Self::BillingReport => (
                "/v1/tenants/me/billing/reports/current",
                Scopes::Always(BILLING_READ),
            ),
            Self::BillingActivityCharges => (
                "/v1/tenants/me/billing/activities/{activity_id}/charges",
                Scopes::Always(BILLING_READ),
            ),
            // Reading the list is not administering it: whoever may read a
            // fleet has to find the workspace it is in first, and the list
            // holds only the accounts they belong to.
            Self::Workspaces => ("/v1/tenants/me/workspaces", Scopes::Always(FLEET_READ)),
            Self::Provider => (
                "/v1/tenants/me/provider",
                Scopes::rw(SECRET_READ, SECRET_WRITE),
            ),
            Self::ModelEntries => (
                "/v1/tenants/me/models",
                Scopes::rw(SECRET_READ, SECRET_WRITE),
            ),
            Self::ModelEntry => ("/v1/tenants/me/models/{id}", Scopes::Always(SECRET_WRITE)),
            Self::ApiKeys => ("/v1/api-keys", Scopes::rw(APIKEY_READ, APIKEY_WRITE)),
            Self::ApiKey => ("/v1/api-keys/{id}", Scopes::wa(APIKEY_WRITE, APIKEY_ADMIN)),
            Self::CurrentUser => ("/v1/users/me", Scopes::Always(NONE)),
            Self::Invites => ("/v1/tenants/me/invites", Scopes::Always(WORKSPACE_ADMIN)),
            Self::Invite => (
                "/v1/tenants/me/invites/{invite_id}",
                Scopes::Always(WORKSPACE_ADMIN),
            ),
            Self::InviteEmail => (
                "/v1/tenants/me/invites/{invite_id}/send",
                Scopes::Always(WORKSPACE_ADMIN),
            ),
            Self::Members => ("/v1/tenants/me/members", Scopes::Always(WORKSPACE_ADMIN)),
            Self::Member => (
                "/v1/tenants/me/members/{user_id}",
                Scopes::Always(WORKSPACE_ADMIN),
            ),
            Self::InvitesForMe => ("/v1/users/me/invites", Scopes::Always(NONE)),
            Self::InviteAcceptance => (
                "/v1/users/me/invites/{invite_id}/accept",
                Scopes::Always(NONE),
            ),
        };
        let meta = RouteMeta::new(Guard::Bearer, RouteClass::Api, template, scopes);
        if matches!(self, Self::ApiKey) {
            meta.with_browser_cors()
        } else {
            meta
        }
    }
}
