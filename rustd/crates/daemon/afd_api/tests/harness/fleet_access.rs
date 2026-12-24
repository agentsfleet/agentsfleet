//! The access seams: which workspace the harness owns, how access is decided,
//! and the browser session a suite signs in as.

use afd_auth::scope::Scope;
use afd_auth::verifier::{TokenUse, VerifiedClaims};

use super::*;

impl Fleet {
    /// Authorizes a minted workspace rather than the datastore-free fixture id.
    pub(crate) fn with_owned_workspace(mut self, workspace: Uuid7) -> Self {
        self.workspaces = Ownership::Stub(OneWorkspace::owning(workspace));
        self
    }

    /// Decides access with the production resolver over this harness's pool.
    ///
    /// For the suites whose subject is the decision itself: memberships and
    /// roles read from Postgres, where the stub would only echo its own answer.
    pub(crate) fn with_live_ownership(mut self) -> Self {
        self.workspaces = Ownership::Live(self.workspace_directory.clone());
        self
    }

    /// Accepts an unmarked bearer as a browser dashboard session.
    ///
    /// Session tokens do not use the credential directory: their verified
    /// claims are the identity. Rebuilding the plane registries here keeps
    /// the fixture on the production authentication path while replacing only
    /// the key-set verifier that would otherwise need network access.
    pub(crate) fn with_dashboard(self, subject: &str) -> Self {
        self.with_dashboard_holding(subject, ScopeSet::EMPTY)
    }

    /// A browser session for `subject` whose token claims `scopes`: the caller
    /// a membership suite needs, since only a session is resolved through the
    /// user row a membership hangs from.
    ///
    /// A session's capabilities come from its own `scopes` claim, which is
    /// what the provider's token template projects, so they are written into
    /// the claim here rather than into the capability source. `None` for an
    /// empty set, the shape of a token that carries no claim at all.
    pub(crate) fn with_dashboard_holding(self, subject: &str, scopes: ScopeSet) -> Self {
        let subject = Subject::new(subject).expect("the fixture subject is not blank");
        let claimed: Vec<&str> = scopes.iter().map(Scope::wire).collect();
        let claims = VerifiedClaims {
            subject,
            tenant: Some(tenant()),
            workspace_scope: None,
            scope_claim: (!claimed.is_empty()).then(|| claimed.join(" ").into_boxed_str()),
            issued_for: TokenUse::BrowserSession,
            profile: None,
        };
        self.verifying(claims, scopes)
    }

    /// An AI app `subject` granted `granted`, while they hold `live`.
    ///
    /// Every bearer is its token here. Which tokens a plane admits is proven on
    /// signed ones, in the daemon's own suite.
    pub(crate) fn with_app(self, subject: &str, granted: &str, live: ScopeSet) -> Self {
        let subject = Subject::new(subject).expect("the fixture subject is not blank");
        let _filed = self.mock_accounts.clone().with_subject(&subject, tenant());
        let claims = VerifiedClaims {
            subject,
            tenant: None,
            workspace_scope: None,
            scope_claim: Some(granted.into()),
            issued_for: TokenUse::McpGrant,
            profile: None,
        };
        self.verifying(claims, live)
    }

    /// Reads every signed token as `claims`, whose subject holds `live`.
    pub(super) fn verifying(mut self, claims: VerifiedClaims, live: ScopeSet) -> Self {
        self.capabilities = self.capabilities.with(&claims.subject, live);
        self.authenticator = Planes::with_api_keys(
            self.runner_lookup.clone(),
            self.account_resolver.clone(),
            self.capabilities.clone(),
            MockVerifier::accepting(claims),
            self.api_keys.clone(),
        );
        self
    }

    /// A deployment that names no address for its MCP server.
    pub(crate) fn without_mcp(mut self) -> Self {
        self.mcp = None;
        self
    }

    /// A handle a long-lived stream test can revoke after the router opens.
    pub(crate) fn ownership(&self) -> OneWorkspace {
        self.workspaces
            .stub()
            .expect("a live-ownership harness decides from Postgres; change the rows, not a stub")
            .clone()
    }
}
