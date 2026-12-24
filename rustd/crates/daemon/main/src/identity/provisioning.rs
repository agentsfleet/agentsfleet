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

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test fixture values are static and valid"
)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use af_core::id::Uuid7;
    use af_crypto::entropy::Entropy;
    use afd_auth::account::{AccountResolver as _, SubjectContext};
    use afd_auth::credential::Presented;
    use afd_auth::error::Unavailable;
    use afd_auth::mock::MockAccounts;
    use afd_auth::principal::Subject;
    use afd_auth::scope::ScopeSet;
    use afd_auth::verifier::{TokenUse, VerifiedProfile};
    use afd_identity::{Transport, UserInfoClient};
    use afd_tenant::signup::Signups;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::{OidcProfiles, ProfileSource, ProvisioningAccounts};

    #[derive(Debug)]
    struct StubProfiles {
        hits: Arc<AtomicUsize>,
        result: Option<VerifiedProfile>,
    }

    impl ProfileSource for StubProfiles {
        fn resolve_profile(
            &self,
            _ctx: SubjectContext<'_>,
        ) -> impl Future<Output = Result<Option<VerifiedProfile>, Unavailable>> + Send {
            self.hits.fetch_add(1, Ordering::SeqCst);
            std::future::ready(Ok(self.result.clone()))
        }
    }

    fn signups() -> Signups {
        Signups::new(afd_db::test_util::unreachable_db(), Entropy::new())
    }

    #[tokio::test]
    async fn existing_subject_and_disallowed_doors_skip_profile_resolution() {
        let existing = Subject::new("usr_existing").expect("subject");
        let fresh = Subject::new("usr_fresh").expect("subject");
        let tenant = Uuid7::parse("0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b").expect("uuid");
        let tok = Presented::new("header.payload.sig").expect("token");
        let hits = Arc::new(AtomicUsize::new(0));
        let profiles = StubProfiles {
            hits: Arc::clone(&hits),
            result: None,
        };
        let resolver = ProvisioningAccounts::new(
            MockAccounts::new().with_subject(&existing, tenant.clone()),
            profiles,
            signups(),
        );

        assert_eq!(
            resolver
                .resolve_account(SubjectContext::cli(&existing, None, &tok))
                .await,
            Ok(Some(tenant))
        );
        assert_eq!(
            resolver
                .resolve_account(SubjectContext::mcp(&fresh, ScopeSet::EMPTY, None, &tok))
                .await,
            Ok(None)
        );
        let browser = SubjectContext {
            subject: &fresh,
            door: TokenUse::BrowserSession,
            granted: None,
            profile: None,
            presented: &tok,
        };
        assert_eq!(resolver.resolve_account(browser).await, Ok(None));
        assert_eq!(hits.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn missing_profile_bad_email_and_db_outage_are_handled_explicitly() {
        let fresh = Subject::new("usr_new").expect("subject");
        let tok = Presented::new("header.payload.sig").expect("token");

        let no_client =
            ProvisioningAccounts::new(MockAccounts::new(), OidcProfiles::new(None), signups());
        assert_eq!(
            no_client
                .resolve_account(SubjectContext::cli(&fresh, None, &tok))
                .await,
            Ok(None)
        );

        let bad_email = VerifiedProfile {
            email: "@example.test".into(),
            display_name: None,
        };
        assert_eq!(
            no_client
                .resolve_account(SubjectContext::cli(&fresh, Some(&bad_email), &tok))
                .await,
            Ok(None)
        );

        let good = VerifiedProfile {
            email: "ada@example.test".into(),
            display_name: Some("Ada".into()),
        };
        assert_eq!(
            no_client
                .resolve_account(SubjectContext::cli(&fresh, Some(&good), &tok))
                .await,
            Err(Unavailable)
        );
    }

    #[tokio::test]
    async fn oidc_profiles_falls_back_to_userinfo_when_token_has_no_profile() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let body =
            r#"{"sub":"usr_ui","email":"ui@example.test","email_verified":true,"name":"UI"}"#;
        let server = tokio::spawn(async move {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let mut buf = Vec::new();
            let mut b = [0_u8; 1];
            while socket.read_exact(&mut b).await.is_ok() {
                buf.push(b[0]);
                if buf.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            drop(socket.write_all(resp.as_bytes()).await);
            drop(socket.shutdown().await);
        });

        let client = UserInfoClient::new(
            format!("http://{addr}/userinfo"),
            Duration::from_secs(5),
            &Transport::Direct,
        )
        .expect("userinfo client");
        let profiles = OidcProfiles::new(Some(client));
        let sub = Subject::new("usr_ui").expect("subject");
        let tok = Presented::new("header.payload.sig").expect("token");
        let found = profiles
            .resolve_profile(SubjectContext::cli(&sub, None, &tok))
            .await
            .expect("userinfo ok");
        server.await.expect("server completes");
        assert_eq!(
            found,
            Some(VerifiedProfile {
                email: "ui@example.test".into(),
                display_name: Some("UI".into()),
            })
        );
    }
}
