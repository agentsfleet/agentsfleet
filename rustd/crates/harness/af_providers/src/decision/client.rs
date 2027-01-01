//! A bounded physical send, with credentials outside sandbox-visible state.

use std::time::Duration;

use crate::transport::REPLY_MAX_BYTES;
use af_crypto::secret::SecretString;
use af_wire::decision::{DecisionApi, DecisionProfile, DecisionRequest, DecisionResult};
use futures_util::{TryStreamExt as _, future::BoxFuture};
use garde::Valid;

/// Opts `TypeSafe` System One calls into its documented 262k per-request and
/// per-question context window (`https://docs.typesafe.ai/models.md#long-context`).
const TYPESAFE_LONG_CONTEXT_HEADER: &str = "TypeSafe-Danger-Zone-Long-Context";

use super::{DecisionEvaluator, document, preflight, wire};
use crate::{
    Result,
    error::{Error, ErrorKind, raise},
};
use guffbolt_ai::wire::retry_after;

/// Initial connect bound for a physical decision call.
// limit: DT01
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// One physical request, its full reply included, may use the whole time its
/// goal check has.
const PHYSICAL_TIMEOUT: Duration = af_wire::durable_task::DECISION_TIME;

/// How long a decision call may take to connect, and to finish.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecisionTimeouts {
    /// Establishing the provider connection.
    pub connect: Duration,
    /// One physical request, its full reply included.
    pub physical: Duration,
}

impl DecisionTimeouts {
    /// The bounds a decision call held before the runner could choose them.
    pub const DEFAULT: Self = Self {
        connect: CONNECT_TIMEOUT,
        physical: PHYSICAL_TIMEOUT,
    };
}

/// One frozen decision profile and its credential, over pooled guarded HTTP.
pub struct DecisionClient {
    client: reqwest::Client,
    profile: Valid<DecisionProfile>,
    credential: SecretString,
    physical: Duration,
}

impl DecisionClient {
    /// Build the guarded HTTP client shared across pooled decision calls.
    ///
    /// # Errors
    /// Preserves a client-construction failure without printing credentials.
    pub fn guarded_http(connect: Duration) -> Result<reqwest::Client> {
        #[expect(
            clippy::disallowed_methods,
            reason = "runner HTTP construction always passes through the shared DNS/redirect guard"
        )]
        af_egress::guarded(reqwest::Client::builder())
            .https_only(true)
            .connect_timeout(connect)
            .retry(reqwest::retry::never())
            .build()
            .map_err(raise::client)
    }

    /// Construct the same guarded transport used by the runner's coding client,
    /// bounded by `timeouts`.
    ///
    /// # Errors
    /// Preserves a client-construction failure without printing credentials.
    pub fn new(
        profile: Valid<DecisionProfile>,
        credential: SecretString,
        timeouts: DecisionTimeouts,
    ) -> Result<Self> {
        let client = Self::guarded_http(timeouts.connect)?;
        Ok(Self::with_client(client, profile, credential).with_physical(timeouts.physical))
    }

    /// The same client, one physical request taking at most `physical`.
    #[must_use]
    pub const fn with_physical(mut self, physical: Duration) -> Self {
        self.physical = physical;
        self
    }

    /// Reuse a configured client; callers preserve guarded DNS, no redirects,
    /// disabled automatic retry and their connection bound; one physical
    /// request takes at most [`DecisionTimeouts::DEFAULT`]'s.
    #[must_use]
    pub const fn with_client(
        client: reqwest::Client,
        profile: Valid<DecisionProfile>,
        credential: SecretString,
    ) -> Self {
        Self {
            client,
            profile,
            credential,
            physical: PHYSICAL_TIMEOUT,
        }
    }

    pub(super) async fn send(
        &self,
        profile: &Valid<DecisionProfile>,
        request: &Valid<DecisionRequest>,
        credential: &SecretString,
    ) -> Result<DecisionResult> {
        if credential.is_empty() {
            return Err(ErrorKind::DecisionPreflight {
                reason: "the decision provider credential is missing",
            }
            .into());
        }
        let endpoint = preflight::check(profile, request)?;
        let body = wire::encode(profile, request)?;
        // Validate the final header once. A builder refusal is known not to
        // have dispatched, and creates no validation-only secret buffer.
        let builder = self
            .client
            .post(endpoint)
            .bearer_auth(credential.expose())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .timeout(self.physical)
            .body(body);
        let builder = if profile.api == DecisionApi::Typesafe {
            builder.header(TYPESAFE_LONG_CONTEXT_HEADER, "true")
        } else {
            builder
        };
        let outbound = builder.build().map_err(|source| {
            Error::from(ErrorKind::DecisionBuild {
                source: source.without_url(),
            })
        })?;
        let response = self.client.execute(outbound).await.map_err(|source| {
            if af_egress::blocked_address(&source) {
                Error::from(ErrorKind::BlockedEndpoint)
            } else {
                Error::lost(source.without_url())
            }
        })?;
        if !response.status().is_success() {
            // Never collect a provider error page: it may echo the private
            // evidence. A native retry reserves a different physical call.
            return Err(ErrorKind::DecisionStatus {
                status: response.status().as_u16(),
                retry_after: retry_after(response.headers()),
            }
            .into());
        }
        let bytes = read(response).await?;
        let document = document::parse(&bytes, profile.api)?;
        Ok(wire::decode(profile, request, &document))
    }
}

impl std::fmt::Debug for DecisionClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DecisionClient")
            .field("model_id", &self.profile.model_id)
            .field("profile_revision", &self.profile.revision)
            .field("api", &self.profile.api)
            .finish_non_exhaustive()
    }
}

impl DecisionEvaluator for DecisionClient {
    fn evaluate<'a>(
        &'a self,
        request: &'a Valid<DecisionRequest>,
    ) -> BoxFuture<'a, Result<DecisionResult>> {
        Box::pin(super::observe::evaluate(
            self,
            &self.profile,
            request,
            &self.credential,
        ))
    }
}

async fn read(response: reqwest::Response) -> Result<Vec<u8>> {
    if response
        .content_length()
        .is_some_and(|size| size > u64::try_from(REPLY_MAX_BYTES).unwrap_or(u64::MAX))
    {
        return Err(ErrorKind::DecisionOversize.into());
    }
    let capacity = response
        .content_length()
        .and_then(|size| usize::try_from(size).ok())
        .map_or(0, |size| size.min(REPLY_MAX_BYTES));
    let mut bytes = Vec::with_capacity(capacity);
    let mut body = response.bytes_stream();
    while let Some(chunk) = body
        .try_next()
        .await
        .map_err(|source| Error::lost(source.without_url()))?
    {
        if bytes.len().saturating_add(chunk.len()) > REPLY_MAX_BYTES {
            return Err(ErrorKind::DecisionOversize.into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
