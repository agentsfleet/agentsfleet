//! Self-hosted Rauthy capability claims (`afd_identity::ClaimSource`).
//!
//! Runs inside `afd_identity::ProviderCapabilities<RauthyClaims<A>>` — the exact
//! same cache, 15-minute outage grace, eviction, and `parse_claim` wrapper used
//! by Clerk's `ProviderClaims`. Reuses [`AccountResolver`] (backed by Postgres
//! `identity.users`) instead of duplicating subject lookups.

use afd_auth::account::AccountResolver;
use afd_auth::principal::Subject;
use afd_auth::scope::signup_owner_claim;
use afd_identity::{ClaimSource, ClaimUnavailable};

/// Reads live capability claim strings for Rauthy subjects via an [`AccountResolver`].
#[derive(Debug, Clone)]
pub struct RauthyClaims<A> {
    accounts: A,
}

impl<A> RauthyClaims<A> {
    /// Binds Rauthy claim resolution to an existing account resolver.
    #[must_use]
    pub const fn new(accounts: A) -> Self {
        Self { accounts }
    }
}

impl<A: AccountResolver + 'static> ClaimSource for RauthyClaims<A> {
    async fn claim(&self, subject: &Subject) -> afd_identity::Result<String, ClaimUnavailable> {
        match self.accounts.resolve_subject(subject).await {
            Ok(Some(_tenant)) => Ok(signup_owner_claim()),
            Ok(None) => Err(ClaimUnavailable::UnknownSubject),
            Err(_unavailable) => Err(ClaimUnavailable::Unreachable),
        }
    }
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test fixture values are static and valid"
)]
mod tests {
    use af_core::id::Uuid7;
    use afd_auth::mock::MockAccounts;
    use afd_auth::principal::Subject;
    use afd_auth::scope::signup_owner_claim;
    use afd_identity::{ClaimSource as _, ClaimUnavailable};

    use super::RauthyClaims;

    #[tokio::test]
    async fn rauthy_claims_maps_existing_missing_and_outage_subjects() {
        let existing = Subject::new("usr_live").expect("valid subject");
        let missing = Subject::new("usr_missing").expect("valid subject");
        let tenant = Uuid7::parse("0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b").expect("valid uuid");
        let accounts = MockAccounts::new().with_subject(&existing, tenant);
        let claims = RauthyClaims::new(accounts.clone());

        assert_eq!(claims.claim(&existing).await, Ok(signup_owner_claim()));
        assert_eq!(
            claims.claim(&missing).await,
            Err(ClaimUnavailable::UnknownSubject)
        );

        accounts.set_unavailable(true);
        assert_eq!(
            claims.claim(&existing).await,
            Err(ClaimUnavailable::Unreachable)
        );
    }
}
