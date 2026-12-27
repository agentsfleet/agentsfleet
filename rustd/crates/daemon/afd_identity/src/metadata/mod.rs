//! Writing a new account's tenant back to the identity provider.
//!
//! The write side of [`crate::provider`]'s read. Both carry the same credential
//! to the same API base; they are separate modules because a claim read decides
//! whether a request proceeds, and this decides nothing at all.
//!
//! # Why a failure here is not a failed signup
//!
//! Signup is two writes — a tenant row, then this. The row is already
//! committed when this runs, and the account exists whether or not the
//! provider hears about it. So the caller logs the outcome and answers 200
//! regardless: a Clerk outage that turned signup into a 500 would refuse
//! accounts it had already created, and the provider would retry the delivery
//! into a duplicate it cannot make.
//!
//! What that costs is real and is the reason [`MetadataUnwritten`] separates
//! its three cases: until the write lands the person's next session token
//! carries no `tenant_id`, so every call they make is refused for want of a
//! tenant. An operator repairs it from the Clerk dashboard, and the log line
//! is how they learn they have to.

use std::time::Duration;

use afd_auth::principal::Subject;
use backon::{ExponentialBuilder, Retryable as _};

use crate::error::{MetadataUnwritten, Result};
use crate::provider::{JSON_MEDIA_TYPE, ProviderSecret};
use crate::users::UsersEndpoint;

/// The sub-resource under a person that holds their metadata.
const METADATA_SEGMENT: &str = "metadata";

/// Bounded attempts for the idempotent signup metadata `PATCH`.
// limit: AU02
const WRITEBACK_MAX_ATTEMPTS: usize = 3;

/// Initial jittered backoff between signup metadata writeback retries.
// not a limit: paces the bounded signup writeback retries
const WRITEBACK_INITIAL_BACKOFF: Duration = Duration::from_millis(200);

/// Maximum jittered backoff between signup metadata writeback retries.
// not a limit: paces the bounded signup writeback retries
const WRITEBACK_MAX_BACKOFF: Duration = Duration::from_millis(800);

/// The merge payload, as the provider reads it.
///
/// A serialised struct rather than a hand-built JSON string: the field names
/// ARE the wire names, so the shape cannot drift from the keys the provider
/// merges on. The provider deep-merges, so sibling keys this daemon knows
/// nothing about — anything an operator or a future dashboard set — survive,
/// and no read-then-write is needed to preserve them.
#[derive(Debug, serde::Serialize)]
struct MetadataMerge<'a> {
    public_metadata: PublicMetadata<'a>,
}

/// The two keys this daemon owns inside that object.
#[derive(Debug, serde::Serialize)]
struct PublicMetadata<'a> {
    tenant_id: &'a str,
    scopes: &'a str,
}

/// Writes account metadata to the identity provider's backend API.
pub struct ProviderMetadata {
    client: reqwest::Client,
    users: UsersEndpoint,
    secret: ProviderSecret,
}

impl std::fmt::Debug for ProviderMetadata {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderMetadata")
            .field("users", &self.users)
            .finish_non_exhaustive()
    }
}

impl ProviderMetadata {
    /// Builds a metadata writer against `api_base`.
    ///
    /// # Errors
    /// [`MetadataUnwritten::Unreachable`] when a client cannot be constructed,
    /// or when `api_base` is not a URL a person's resource can be appended to.
    pub fn new(
        api_base: impl Into<Box<str>>,
        secret: ProviderSecret,
        timeout: Duration,
        transport: &crate::Transport,
    ) -> Result<Self, MetadataUnwritten> {
        let users = UsersEndpoint::parse(&api_base.into()).ok_or(MetadataUnwritten::Unreachable)?;
        let client = transport
            .builder(timeout)
            .build()
            .map_err(|_unbuildable| MetadataUnwritten::Unreachable)?;
        Ok(Self {
            client,
            users,
            secret,
        })
    }

    /// Merges a new account's tenant and owner grant into the subject's
    /// `public_metadata`.
    ///
    /// # Errors
    /// [`MetadataUnwritten`] — whichever of the three the attempt produced.
    /// Every one of them is the caller's to log and swallow, never to answer
    /// the delivery with.
    pub async fn write_signup(
        &self,
        subject: &Subject,
        tenant_id: &str,
        scopes: &str,
    ) -> Result<(), MetadataUnwritten> {
        // A dot-segment subject names no person; the write is never sent.
        let url = self
            .users
            .person(subject, &[METADATA_SEGMENT])
            .ok_or(MetadataUnwritten::Unreachable)?;
        // Serialised here rather than through reqwest's `json` helper: this
        // workspace builds reqwest without that feature, and the read next
        // door already spells its own media-type header for the same reason.
        // Two `&str` fields cannot fail to serialise; the arm exists because
        // `expect` in a request path is a panic waiting for a refactor.
        let payload = serde_json::to_vec(&MetadataMerge {
            public_metadata: PublicMetadata { tenant_id, scopes },
        })
        .map_err(|_unserialisable| MetadataUnwritten::Unreachable)?;

        let schedule = ExponentialBuilder::new()
            .with_min_delay(WRITEBACK_INITIAL_BACKOFF)
            .with_max_delay(WRITEBACK_MAX_BACKOFF)
            .with_max_times(WRITEBACK_MAX_ATTEMPTS - 1)
            .with_jitter();

        let attempt = async || -> Result<(), (MetadataUnwritten, bool)> {
            let response = self
                .client
                .patch(url.clone())
                .bearer_auth(self.secret.expose())
                .header(reqwest::header::CONTENT_TYPE, JSON_MEDIA_TYPE)
                .body(payload.clone())
                .send()
                .await
                .map_err(|failure| {
                    // Hoisted out of the macro for the reason the read hoists it:
                    // `tracing`'s `log` feature is on across this workspace, so a
                    // call inside an event field compiles twice.
                    //
                    // The URL is NOT logged: it carries the subject, and a line
                    // naming whose account was being repaired is a record of who
                    // signed up and when. `without_url()` strips the URL from Display.
                    let cause = failure.without_url().to_string();
                    let error_code = af_core::error_code::AUTH_UNAVAILABLE.as_str();
                    tracing::warn!(cause, error_code, event = "metadata_writeback_failed");
                    (MetadataUnwritten::Unreachable, true)
                })?;

            let code = response.status().as_u16();
            if let Some(refusal) = Self::classify(code) {
                let error_code = af_core::error_code::AUTH_UNAVAILABLE.as_str();
                tracing::warn!(code, error_code, event = "metadata_writeback_rejected");
                return Err((refusal, Self::is_retryable_status(code)));
            }
            tracing::debug!(code, event = "metadata_writeback_ok");
            Ok(())
        };

        attempt
            .retry(schedule)
            .when(|(_outcome, retryable)| *retryable)
            .await
            .map_err(|(outcome, _retryable)| outcome)
    }

    const fn is_retryable_status(status: u16) -> bool {
        matches!(status, 408 | 429 | 500..=599)
    }

    /// Maps a response status onto the three outcomes an operator acts on
    /// differently.
    ///
    /// A separate function for the same reason the read's
    /// `ProviderClaims::classify` is: every branch is provable without
    /// standing up a listener.
    #[must_use]
    pub const fn classify(status: u16) -> Option<MetadataUnwritten> {
        match status {
            200..=299 => None,
            401 | 403 => Some(MetadataUnwritten::Unauthorized),
            404 => Some(MetadataUnwritten::UnknownSubject),
            _ => Some(MetadataUnwritten::Unreachable),
        }
    }
}

#[cfg(test)]
mod tests;
