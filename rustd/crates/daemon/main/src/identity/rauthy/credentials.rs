//! Self-hosted Rauthy credential directory (`CredentialDirectory`):
//! Postgres runner/user lookups plus JIT verified-email account creation.

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_auth::credential::Presented;
use afd_auth::directory::{CredentialDirectory, Digest, RunnerRecord};
use afd_auth::error::Unavailable;
use afd_auth::principal::Subject;
use afd_auth::verifier::VerifiedProfile;
use afd_db::Db;
use afd_identity::UserInfoClient;
use afd_state::Credentials;
use afd_tenant::signup::{NewAccount, Signups, personal_tenant_name};

/// Rauthy credential directory backed by Postgres with JIT verified-email bootstrap.
#[derive(Debug, Clone)]
pub struct RauthyCredentials {
    credentials: Credentials,
    signups: Signups,
    userinfo: Option<UserInfoClient>,
}

impl RauthyCredentials {
    /// Builds a Rauthy directory with optional OIDC `/userinfo` profile fallback.
    #[must_use]
    pub fn new(database: Db, entropy: Entropy, userinfo: Option<UserInfoClient>) -> Self {
        Self {
            credentials: Credentials::new(database.clone()),
            signups: Signups::new(database, entropy),
            userinfo,
        }
    }

    async fn resolve_verified_profile(
        &self,
        subject: &Subject,
        profile: Option<&VerifiedProfile>,
        presented: &Presented,
    ) -> Result<Option<VerifiedProfile>, Unavailable> {
        if let Some(present) = profile {
            return Ok(Some(present.clone()));
        }
        let Some(client) = &self.userinfo else {
            return Ok(None);
        };
        client
            .fetch(presented.expose(), subject)
            .await
            .map_err(|_unreachable| Unavailable)
    }

    async fn bootstrap_from_profile(
        &self,
        subject: &Subject,
        verified: &VerifiedProfile,
    ) -> Result<Option<Uuid7>, Unavailable> {
        let Some(tenant_name) = personal_tenant_name(&verified.email) else {
            return Ok(None);
        };
        let opened = self
            .signups
            .bootstrap(
                NewAccount {
                    oidc_subject: subject.as_str(),
                    email: &verified.email,
                    display_name: verified.display_name.as_deref(),
                },
                tenant_name,
                af_core::clock::now(),
            )
            .await
            .map_err(|failure| {
                let error_code = af_core::error_code::AUTH_UNAVAILABLE.as_str();
                let cause_error_code = failure.code().as_str();
                let reason = failure.to_string();
                tracing::warn!(
                    error_code,
                    cause_error_code,
                    reason,
                    event = "jit_account_bootstrap_failed"
                );
                Unavailable
            })?;
        tracing::info!(created = opened.created, event = "jit_account_bootstrapped");
        Ok(Some(opened.tenant_id))
    }
}

impl CredentialDirectory for RauthyCredentials {
    async fn resolve_runner(&self, digest: &Digest) -> Result<Option<RunnerRecord>, Unavailable> {
        self.credentials.resolve_runner(digest).await
    }

    async fn resolve_subject(&self, subject: &Subject) -> Result<Option<Uuid7>, Unavailable> {
        self.credentials.resolve_subject(subject).await
    }

    async fn resolve_or_bootstrap(
        &self,
        subject: &Subject,
        profile: Option<&VerifiedProfile>,
        presented: &Presented,
    ) -> Result<Option<Uuid7>, Unavailable> {
        if let Some(tenant) = self.credentials.resolve_subject(subject).await? {
            return Ok(Some(tenant));
        }
        let Some(verified) = self
            .resolve_verified_profile(subject, profile, presented)
            .await?
        else {
            return Ok(None);
        };
        self.bootstrap_from_profile(subject, &verified).await
    }
}
