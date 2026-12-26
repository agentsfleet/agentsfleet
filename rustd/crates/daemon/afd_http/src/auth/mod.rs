//! Proving a credential at the HTTP edge, and carrying it to a handler.

mod guard;
#[cfg(test)]
mod guard_tests;
mod identity;
mod ownership;
mod person;
mod request;
mod runner_stream;

use afd_auth::account::AccountResolver;
use afd_auth::api_key::{ApiKeyVerifier, NoApiKeyVerifier};
use afd_auth::authenticate::Registry;
use afd_auth::capability::CapabilitySource;
use afd_auth::principal::Principal;
use afd_auth::runner::RunnerLookup;
use afd_auth::verifier::{NoVerifier, TokenVerifier};
use afd_auth::{Error, Plane};

use crate::route::Guard;

pub use self::guard::{Challenge, Gate, prove, reject};
pub use self::identity::RunnerIdentity;
pub use self::ownership::{
    Acting, DETAIL_NOT_YOURS, OrgContext, Owned, Owner, TenantOwned, WorkspaceContext,
    authorize_tenant, authorize_workspace, own, own_tenant,
};
pub use self::person::PersonIdentity;
pub use self::request::{
    AlreadyProven, AuthenticationResult, BearerAuthentication, RequestAuthentication, bearer_header,
};
pub use self::runner_stream::{
    AuthenticatedRunnerCredential, AuthenticatedRunnerStream, ConnectionAuthenticationResult,
    ConnectionCredentials, NativeRunnerConnection, RunnerConnectionAuthentication,
    RunnerStreamAuthentication,
};

/// What proves a credential presented on a plane.
pub trait Authenticator: Send + Sync + std::fmt::Debug + 'static {
    /// Proves `header` for `plane`.
    ///
    /// # Errors
    /// The plane's refusal, or the class's own.
    fn authenticate(
        &self,
        plane: Plane,
        header: Option<&str>,
    ) -> impl Future<Output = Result<Principal, Error>> + Send;
}

/// One registry per plane, over one runner lookup, account resolver,
/// capability source, token verifier, and external API-key verifier.
#[derive(Debug, Clone)]
pub struct Planes<R, A, C, V = NoVerifier, K = NoApiKeyVerifier> {
    tenant: Registry<R, A, C, V, K>,
    runner: Registry<R, A, C, V, K>,
    mcp: Registry<R, A, C, V, K>,
}

impl<R, A, C, V> Planes<R, A, C, V, NoApiKeyVerifier>
where
    R: RunnerLookup + Clone,
    A: AccountResolver + Clone,
    C: CapabilitySource + Clone,
    V: TokenVerifier + Clone,
{
    /// Builds every plane with no external API-key verifier configured.
    pub fn new(runners: R, accounts: A, capabilities: C, verifier: V) -> Self {
        Self::with_api_keys(runners, accounts, capabilities, verifier, NoApiKeyVerifier)
    }
}

impl<R, A, C, V, K> Planes<R, A, C, V, K>
where
    R: RunnerLookup + Clone,
    A: AccountResolver + Clone,
    C: CapabilitySource + Clone,
    V: TokenVerifier + Clone,
    K: ApiKeyVerifier + Clone,
{
    /// Builds every plane over one set of seams, including an API-key verifier.
    pub fn with_api_keys(
        runners: R,
        accounts: A,
        capabilities: C,
        verifier: V,
        api_keys: K,
    ) -> Self {
        Self {
            tenant: Registry::with_api_keys(
                Plane::Tenant,
                runners.clone(),
                accounts.clone(),
                capabilities.clone(),
                verifier.clone(),
                api_keys.clone(),
            ),
            runner: Registry::with_api_keys(
                Plane::Runner,
                runners.clone(),
                accounts.clone(),
                capabilities.clone(),
                verifier.clone(),
                api_keys.clone(),
            ),
            mcp: Registry::with_api_keys(
                Plane::Mcp,
                runners,
                accounts,
                capabilities,
                verifier,
                api_keys,
            ),
        }
    }

    const fn of(&self, plane: Plane) -> &Registry<R, A, C, V, K> {
        match plane {
            Plane::Tenant => &self.tenant,
            Plane::Runner => &self.runner,
            Plane::Mcp => &self.mcp,
        }
    }
}

impl<R, A, C, V, K> Authenticator for Planes<R, A, C, V, K>
where
    R: RunnerLookup + Clone + 'static,
    A: AccountResolver + Clone + 'static,
    C: CapabilitySource + Clone + 'static,
    V: TokenVerifier + Clone + 'static,
    K: ApiKeyVerifier + Clone + 'static,
{
    async fn authenticate(&self, plane: Plane, header: Option<&str>) -> Result<Principal, Error> {
        match header {
            Some(value) => self.of(plane).authenticate_header(value).await,
            None => Err(plane.refusal()),
        }
    }
}

/// The credential plane a guard proves against, or `None` when the route is
/// authenticated by its payload rather than by a bearer.
#[must_use]
pub const fn plane_of(guard: Guard) -> Option<Plane> {
    match guard {
        Guard::Bearer => Some(Plane::Tenant),
        Guard::RunnerBearer => Some(Plane::Runner),
        Guard::McpBearer => Some(Plane::Mcp),
        Guard::Open | Guard::WebhookHmac | Guard::WebhookSignature | Guard::PayloadSigned => None,
    }
}

#[cfg(test)]
mod tests {
    use afd_auth::{Error, NoCapabilitySource, NoVerifier, Plane};

    use super::{Authenticator as _, Planes};

    #[tokio::test]
    async fn planes_new_defaults_to_no_api_key_verifier() {
        let credentials = afd_state::Credentials::new(afd_db::test_util::unreachable_db());
        let planes = Planes::new(
            credentials.clone(),
            credentials,
            NoCapabilitySource,
            NoVerifier,
        );
        let refused = planes
            .authenticate(Plane::Tenant, Some("Bearer ak_probe_without_verifier"))
            .await
            .err();
        assert_eq!(refused, Some(Error::InvalidOrMissingToken));
    }
}
