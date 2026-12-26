//! Public request and receipt types carried across a connect round-trip.

use af_core::id::Uuid7;
use af_crypto::secret::SecretBytes;

use crate::provider::Provider;

/// Where a person is sent to consent, or why they cannot be.
#[derive(Debug, Clone)]
pub enum Started {
    /// The provider's consent screen, with this round-trip's state on it.
    Consent(String),
    /// This deployment has configured no app for the provider, or retired it.
    ///
    /// A value rather than an error, because nothing failed: an operator has
    /// not set the connector up, and the caller renders `UZ-CONN-001` for it.
    NotConfigured,
    /// No published app is this provider, so there is nowhere to send anybody.
    /// The caller answers it as a provider nobody has heard of.
    Unlisted,
}

/// What one connect is being started for.
#[derive(Debug, Clone, Copy)]
pub struct Starting<'s> {
    /// The workspace holding this deployment's own platform credentials.
    pub admin: &'s Uuid7,
    /// The organization (tenant) being connected.
    pub tenant: &'s Uuid7,
    /// What is being connected to.
    pub provider: Provider,
    /// Who pressed Connect, as the identity provider names them.
    pub subject: &'s str,
    /// Where the provider sends the browser back.
    pub redirect_uri: &'s str,
    /// What this deployment signs install states with.
    pub secret: &'s SecretBytes,
}

/// A state that has been verified, checked against its starter, and SPENT.
#[derive(Clone)]
pub struct Spent {
    pub(crate) authenticated_subject: String,
    pub(crate) nonce: String,
    /// The organization (tenant) this connect lands in.
    pub(crate) tenant: Uuid7,
}

impl std::fmt::Debug for Spent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spent")
            .field("tenant", &self.tenant)
            .finish_non_exhaustive()
    }
}

impl Spent {
    /// The organization (tenant) this connect lands in.
    #[must_use]
    pub const fn tenant(&self) -> &Uuid7 {
        &self.tenant
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::expect_used, reason = "test asserts invariants")]
    use super::Spent;
    use af_core::id::Uuid7;

    /// A spent round-trip reaches logs by its tenant, never by the person who completed it.
    #[test]
    fn a_spent_round_trip_debugs_without_its_subject() {
        let tenant = Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e9f").expect("UUIDv7");
        let spent = Spent {
            nonce: String::new(),
            authenticated_subject: "user_who_finished_it".to_owned(),
            tenant,
        };
        assert_eq!(
            format!("{spent:?}"),
            r#"Spent { tenant: Uuid7("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e9f"), .. }"#
        );
    }
}
