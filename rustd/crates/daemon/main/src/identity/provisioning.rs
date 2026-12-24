//! Composable first-login account provisioning for webhook-less `OpenID` Connect providers.
//!
//! Webhook-backed providers (such as Clerk) resolve subjects through plain
//! Postgres [`AccountResolver`] lookups. Webhook-less providers (such as
//! Rauthy) wrap that same resolver in [`ProvisioningAccounts`] with a
//! [`ProfileSource`], keeping provisioning logic reusable and completely
//! separate from both `afd_auth` and runner credentials.

use af_core::id::Uuid7;
use afd_auth::account::{AccountResolver, SubjectContext};
use afd_auth::error::Unavailable;
use afd_auth::principal::Subject;
use afd_auth::verifier::VerifiedProfile;
use afd_identity::UserInfoClient;
use afd_tenant::signup::{NewAccount, Signups, personal_tenant_name};

/// Resolves a verified user profile for first-login account creation.
pub trait ProfileSource: Send + Sync + std::fmt::Debug {
    /// Returns a verified email/name profile from verified token claims or the
    /// identity provider's profile endpoint.
    ///
    /// # Errors
    /// [`Unavailable`] when the identity provider could not be reached.
    fn resolve_profile(
        &self,
        ctx: SubjectContext<'_>,
    ) -> impl Future<Output = Result<Option<VerifiedProfile>, Unavailable>> + Send;
}

/// Standard `OpenID` Connect profile source: uses verified token claims first,
/// falling back to `/userinfo` when configured.
#[derive(Debug, Clone)]
pub struct OidcProfiles(Option<UserInfoClient>);

impl OidcProfiles {
    /// Wraps an optional discovered `/userinfo` client.
    #[must_use]
    pub const fn new(userinfo: Option<UserInfoClient>) -> Self {
        Self(userinfo)
    }
}

impl ProfileSource for OidcProfiles {
    async fn resolve_profile(
        &self,
        ctx: SubjectContext<'_>,
    ) -> Result<Option<VerifiedProfile>, Unavailable> {
        if let Some(profile) = ctx.profile {
            return Ok(Some(profile.clone()));
        }
        let Some(client) = &self.0 else {
            return Ok(None);
        };
        client
            .fetch(ctx.presented.expose(), ctx.subject)
            .await
            .map_err(|_unreachable| Unavailable)
    }
}

/// Decorator over any [`AccountResolver`] that opens an account on first
/// verified login when the caller's auth door permits provisioning.
#[derive(Debug, Clone)]
pub struct ProvisioningAccounts<A, P> {
    accounts: A,
    profiles: P,
    signups: Signups,
}

impl<A, P> ProvisioningAccounts<A, P> {
    /// Composes a read-only `accounts` resolver with a `profiles` source and `signups` store.
    #[must_use]
    pub const fn new(accounts: A, profiles: P, signups: Signups) -> Self {
        Self {
            accounts,
            profiles,
            signups,
        }
    }
}

async fn open_account(
    signups: &Signups,
    subject: &Subject,
    profile: &VerifiedProfile,
) -> Result<Option<Uuid7>, Unavailable> {
    let Some(tenant_name) = personal_tenant_name(&profile.email) else {
        return Ok(None);
    };
    let account = NewAccount {
        oidc_subject: subject.as_str(),
        email: &profile.email,
        display_name: profile.display_name.as_deref(),
    };
    let opened = signups
        .bootstrap(account, tenant_name, af_core::clock::now())
        .await
        .map_err(|failure| {
            let error_code = af_core::error_code::AUTH_UNAVAILABLE.as_str();
            let cause_error_code = failure.code().as_str();
            let reason = failure.to_string();
            tracing::warn!(
                error_code,
                cause_error_code,
                reason,
                event = "account_provision_failed"
            );
            Unavailable
        })?;
    tracing::info!(created = opened.created, event = "account_provisioned");
    Ok(Some(opened.tenant_id))
}

impl<A: AccountResolver, P: ProfileSource> AccountResolver for ProvisioningAccounts<A, P> {
    async fn resolve_subject(&self, subject: &Subject) -> Result<Option<Uuid7>, Unavailable> {
        self.accounts.resolve_subject(subject).await
    }

    async fn resolve_account(&self, ctx: SubjectContext<'_>) -> Result<Option<Uuid7>, Unavailable> {
        if let Some(tenant) = self.accounts.resolve_subject(ctx.subject).await? {
            return Ok(Some(tenant));
        }
        if !ctx.allows_provisioning() {
            return Ok(None);
        }
        let Some(profile) = self.profiles.resolve_profile(ctx).await? else {
            return Ok(None);
        };
        open_account(&self.signups, ctx.subject, &profile).await
    }
}
