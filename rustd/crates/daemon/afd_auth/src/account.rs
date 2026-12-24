//! Resolving a verified external identity subject (`sub`) to its home tenant.
//!
//! Webhook-backed providers (such as Clerk) perform pure read-only lookups in
//! `identity.users` and inherit [`AccountResolver::resolve_account`].
//! Webhook-less providers (such as Rauthy) compose a provisioning decorator
//! over the same seam so first-login account creation never leaks into
//! `afd_auth`.

use af_core::id::Uuid7;

use crate::credential::Presented;
use crate::error::Unavailable;
use crate::principal::Subject;
use crate::scope::ScopeSet;
use crate::verifier::{TokenUse, VerifiedProfile};

/// Verified token facts passed to [`AccountResolver::resolve_account`].
///
/// Packages the caller's subject, auth door ([`TokenUse`]), parsed token scopes,
/// optional verified profile, and presented token so each provider backend can
/// implement its own account-resolution policy without leaking provider rules
/// into `afd_auth`.
#[derive(Debug, Clone, Copy)]
pub struct SubjectContext<'a> {
    /// Verified external subject (`sub`).
    pub subject: &'a Subject,
    /// Auth door the token entered through (`CliIdentity`, `McpGrant`, `BrowserSession`).
    pub door: TokenUse,
    /// Scopes carried on the token when the door carries a grant (e.g. `McpGrant`).
    pub granted: Option<ScopeSet>,
    /// Verified profile lifted from token claims, when present.
    pub profile: Option<&'a VerifiedProfile>,
    /// Presented bearer credential, available when a backend consults `/userinfo`.
    pub presented: &'a Presented,
}

impl<'a> SubjectContext<'a> {
    /// Builds a context for a Command-Line Interface identity token.
    #[must_use]
    pub const fn cli(
        subject: &'a Subject,
        profile: Option<&'a VerifiedProfile>,
        presented: &'a Presented,
    ) -> Self {
        Self {
            subject,
            door: TokenUse::CliIdentity,
            granted: None,
            profile,
            presented,
        }
    }

    /// Builds a context for an MCP access grant with its already-parsed scopes.
    #[must_use]
    pub const fn mcp(
        subject: &'a Subject,
        granted: ScopeSet,
        profile: Option<&'a VerifiedProfile>,
        presented: &'a Presented,
    ) -> Self {
        Self {
            subject,
            door: TokenUse::McpGrant,
            granted: Some(granted),
            profile,
            presented,
        }
    }

    /// Whether this auth door permits first-login account creation for a
    /// provider without signup webhooks (`CliIdentity`, or `McpGrant` carrying
    /// at least one granted scope — never a zero-scope token or browser session).
    #[must_use]
    pub fn allows_provisioning(&self) -> bool {
        match self.door {
            TokenUse::CliIdentity => true,
            TokenUse::McpGrant => self.granted.is_some_and(|scopes| !scopes.is_empty()),
            TokenUse::BrowserSession => false,
        }
    }
}

/// Resolves an external identity subject (`oidc_subject`) to its home tenant.
///
/// # Errors
/// [`Unavailable`] when the datastore or identity provider could not answer —
/// never for a subject that simply matches nothing, which is `Ok(None)`.
pub trait AccountResolver: Send + Sync + std::fmt::Debug {
    /// Pure read-only lookup of `subject` in `identity.users`.
    ///
    /// Returns `Ok(None)` when no active user row matches (e.g. unprovisioned
    /// or deleted user), causing authentication to fail closed.
    ///
    /// # Errors
    /// [`Unavailable`] when the datastore could not answer.
    fn resolve_subject(
        &self,
        subject: &Subject,
    ) -> impl Future<Output = Result<Option<Uuid7>, Unavailable>> + Send;

    /// Resolves a verified token's subject to its home tenant for the door in `ctx`.
    ///
    /// Webhook-backed providers inherit this read-only default (`resolve_subject`);
    /// webhook-less providers override it via a provisioning decorator.
    ///
    /// # Errors
    /// [`Unavailable`] when the datastore or identity provider could not answer.
    fn resolve_account(
        &self,
        ctx: SubjectContext<'_>,
    ) -> impl Future<Output = Result<Option<Uuid7>, Unavailable>> + Send {
        self.resolve_subject(ctx.subject)
    }
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test fixture values are static and valid"
)]
mod tests {
    use super::*;
    use crate::scope::Scope;

    #[test]
    fn subject_context_allows_provisioning_only_for_cli_and_non_empty_mcp_grants() {
        let sub = Subject::new("usr_1").expect("valid subject");
        let tok = Presented::new("header.payload.sig").expect("valid token");

        assert!(SubjectContext::cli(&sub, None, &tok).allows_provisioning());
        assert!(
            SubjectContext::mcp(&sub, ScopeSet::EMPTY.insert(Scope::FleetRead), None, &tok)
                .allows_provisioning()
        );
        assert!(!SubjectContext::mcp(&sub, ScopeSet::EMPTY, None, &tok).allows_provisioning());

        let browser = SubjectContext {
            subject: &sub,
            door: TokenUse::BrowserSession,
            granted: None,
            profile: None,
            presented: &tok,
        };
        assert!(!browser.allows_provisioning());
    }
}
