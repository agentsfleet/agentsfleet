//! Self-hosted Rauthy capability claims (`afd_identity::ClaimSource`).
//!
//! Runs inside `afd_identity::ProviderCapabilities<RauthyClaims>` — the exact
//! same cache, 15-minute outage grace, eviction, and `parse_claim` wrapper used
//! by Clerk's `ProviderClaims`. Today every provisioned Rauthy user receives
//! `signup_owner_claim()` (`TENANT_OWNER_GRANT`); future operator-scope lookup
//! from Rauthy custom user attributes plugs directly into [`RauthyClaims::claim`]
//! with zero changes outside this file.

use afd_auth::principal::Subject;
use afd_auth::scope::signup_owner_claim;
use afd_identity::{ClaimSource, ClaimUnavailable};
use afd_tenant::signup::Signups;

/// Reads live capability claim strings for Rauthy subjects.
#[derive(Debug, Clone)]
pub struct RauthyClaims {
    signups: Signups,
}

impl RauthyClaims {
    /// Binds Rauthy claim resolution to the tenant signup directory.
    #[must_use]
    pub const fn new(signups: Signups) -> Self {
        Self { signups }
    }
}

impl ClaimSource for RauthyClaims {
    async fn claim(&self, subject: &Subject) -> afd_identity::Result<String, ClaimUnavailable> {
        let exists = self
            .signups
            .subject_exists(subject.as_str())
            .await
            .map_err(|failure| {
                let error_code = af_core::error_code::AUTH_UNAVAILABLE.as_str();
                let cause_error_code = failure.code().as_str();
                let reason = failure.to_string();
                tracing::warn!(
                    error_code,
                    cause_error_code,
                    reason,
                    event = "rauthy_claims_lookup_failed"
                );
                ClaimUnavailable::Unreachable
            })?;
        if exists {
            Ok(signup_owner_claim())
        } else {
            Err(ClaimUnavailable::UnknownSubject)
        }
    }
}
