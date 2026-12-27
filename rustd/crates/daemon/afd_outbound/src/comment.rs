//! Generic outbound comment poster parameterized by [`CommentProtocol`] and
//! [`TokenSource`], eliminating per-provider retry/dedup/logging boilerplate.

use std::time::{Duration, Instant};

use af_core::id::Uuid7;
use afd_app::{Grants, Provider};
use serde::de::DeserializeOwned;

use crate::delivery::Outgoing;
use crate::marker::{
    DEFAULT_CHECK_DEADLINE, DEFAULT_POST_DEADLINE, append_turn_marker, classify_http_status,
    elapsed_ms, log_delivered, log_failed, parse_retry_after, with_retry_after,
};
use crate::poster::{Deliver, Verdict};
use crate::token::{OutboundAuth, TokenLookup, TokenSource};

/// Outcome of scanning one page of thread comments during `redeliver()`; `P`
/// names the next page as the vendor does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageScan<P> {
    /// Turn marker already present on the thread; skip reposting.
    Found,
    /// Marker absent on this page; continue scanning from the next page.
    Next(P),
    /// Marker absent across every page; safe to post.
    Absent,
    /// Comment history could not be verified reliably; hold retry with `Verdict`.
    Failed(&'static str, Verdict),
}

/// Provider-specific wire shape for posting a comment reply and checking for a
/// prior delivery carrying our hidden turn marker.
pub trait CommentProtocol: Send + Sync + Clone + std::fmt::Debug + 'static {
    /// Connector provider identity (used for token lookup and structured logs).
    const PROVIDER: Provider;

    /// Parsed JSON destination carried in `Outgoing::destination`.
    type Destination: DeserializeOwned + Send + Sync;

    /// Where a page of comments starts: a number, or the vendor's own cursor.
    /// The default is the first page.
    type Page: Default + Send + Sync;

    /// Whether a deserialized destination holds valid non-empty coordinates.
    fn validate_destination(dest: &Self::Destination) -> bool;

    /// Builds the HTTP request that fetches `page` of thread comments for retry
    /// deduplication.
    ///
    /// # Errors
    /// Returns a static diagnostic code when required destination metadata is absent.
    fn build_check_page(
        &self,
        http: &reqwest::Client,
        dest: &Self::Destination,
        auth: &OutboundAuth,
        page: &Self::Page,
    ) -> Result<reqwest::RequestBuilder, &'static str>;

    /// Inspects one decoded response page (`None` for HTTP 204 No Content).
    #[must_use]
    fn scan_check_page(
        &self,
        body: Option<&serde_json::Value>,
        turn_id: &Uuid7,
        page: &Self::Page,
    ) -> PageScan<Self::Page>;

    /// Builds the HTTP request that posts `marked_body` to the vendor thread.
    ///
    /// # Errors
    /// Returns a static diagnostic code when required destination metadata is absent.
    fn build_post(
        &self,
        http: &reqwest::Client,
        dest: &Self::Destination,
        auth: &OutboundAuth,
        marked_body: &str,
    ) -> Result<reqwest::RequestBuilder, &'static str>;

    /// Optional vendor-specific body failure check on HTTP 2xx (e.g. GraphQL `errors`).
    #[must_use]
    fn check_post_body(_body: &str) -> Option<(&'static str, Verdict)> {
        None
    }
}

/// Posts settled fleet answers through any [`CommentProtocol`].
#[derive(Debug, Clone)]
pub struct CommentPoster<P, T = Grants> {
    protocol: P,
    tokens: T,
    http: reqwest::Client,
    post_deadline: Duration,
    check_deadline: Duration,
}

impl<P: CommentProtocol, T: TokenSource> CommentPoster<P, T> {
    /// Constructs a generic poster for `protocol`.
    #[must_use]
    pub const fn with_protocol(protocol: P, tokens: T, http: reqwest::Client) -> Self {
        Self {
            protocol,
            tokens,
            http,
            post_deadline: DEFAULT_POST_DEADLINE,
            check_deadline: DEFAULT_CHECK_DEADLINE,
        }
    }

    fn parse_destination(job: &Outgoing) -> Result<P::Destination, Verdict> {
        let provider = P::PROVIDER.id();
        let Ok(dest) = serde_json::from_str::<P::Destination>(&job.destination) else {
            return Err(log_failed(
                provider,
                job,
                "destination_unreadable",
                Verdict::Permanent,
            ));
        };
        if !P::validate_destination(&dest) {
            return Err(log_failed(
                provider,
                job,
                "destination_invalid",
                Verdict::Permanent,
            ));
        }
        Ok(dest)
    }

    async fn resolve_auth(&self, job: &Outgoing) -> Result<OutboundAuth, Verdict> {
        let provider = P::PROVIDER.id();
        match self
            .tokens
            .resolve(&job.tenant_id, Some(&job.fleet_id), P::PROVIDER)
            .await
        {
            TokenLookup::Ready(auth) => Ok(auth),
            TokenLookup::Retryable(reason) => {
                Err(log_failed(provider, job, reason, Verdict::Retryable))
            }
            TokenLookup::Permanent(reason) => {
                Err(log_failed(provider, job, reason, Verdict::Permanent))
            }
        }
    }

    /// Inspects thread comment history, page after page, within
    /// `self.check_deadline`.
    ///
    /// Fails closed when comment history cannot be read so retries never
    /// double-post during an upstream outage or malformed response.
    async fn check_already_posted(
        &self,
        dest: &P::Destination,
        auth: &OutboundAuth,
        job: &Outgoing,
    ) -> Result<bool, Verdict> {
        let provider = P::PROVIDER.id();
        let deadline = Instant::now() + self.check_deadline;
        let mut page = P::Page::default();
        loop {
            let builder = self
                .protocol
                .build_check_page(&self.http, dest, auth, &page)
                .map_err(|reason| log_failed(provider, job, reason, Verdict::Permanent))?;
            let body = crate::marker::optional_comment_page::<serde_json::Value>(builder, deadline)
                .await
                .map_err(|verdict| log_failed(provider, job, "check_history_failed", verdict))?;
            match self
                .protocol
                .scan_check_page(body.as_ref(), &job.turn_id, &page)
            {
                PageScan::Found => return Ok(true),
                PageScan::Absent => return Ok(false),
                PageScan::Next(next) => page = next,
                PageScan::Failed(reason, verdict) => {
                    return Err(log_failed(provider, job, reason, verdict));
                }
            }
        }
    }

    async fn post_comment(
        &self,
        dest: &P::Destination,
        auth: &OutboundAuth,
        job: &Outgoing,
        attempt: &'static str,
    ) -> Verdict {
        let provider = P::PROVIDER.id();
        let started = Instant::now();
        let marked = append_turn_marker(&job.answer, &job.turn_id);
        let builder = match self.protocol.build_post(&self.http, dest, auth, &marked) {
            Ok(builder) => builder,
            Err(reason) => return log_failed(provider, job, reason, Verdict::Permanent),
        };
        let Ok(response) = builder.timeout(self.post_deadline).send().await else {
            return log_failed(provider, job, "post_transport_failed", Verdict::Retryable);
        };
        let retry_after = parse_retry_after(response.headers());
        let verdict = with_retry_after(
            classify_http_status(response.status().as_u16()),
            retry_after,
        );
        if verdict != Verdict::Delivered {
            return log_failed(provider, job, "post_http_rejected", verdict);
        }
        let body = response.text().await.unwrap_or_default();
        if let Some((reason, body_verdict)) = P::check_post_body(&body) {
            return log_failed(provider, job, reason, body_verdict);
        }
        log_delivered(provider, &job.workspace_id, attempt, elapsed_ms(started));
        Verdict::Delivered
    }
}

impl<P: CommentProtocol, T: TokenSource> Deliver for CommentPoster<P, T> {
    async fn deliver(&self, job: &Outgoing) -> Verdict {
        let dest = match Self::parse_destination(job) {
            Ok(dest) => dest,
            Err(verdict) => return verdict,
        };
        let auth = match self.resolve_auth(job).await {
            Ok(auth) => auth,
            Err(verdict) => return verdict,
        };
        self.post_comment(&dest, &auth, job, "first").await
    }

    async fn redeliver(&self, job: &Outgoing) -> Verdict {
        let dest = match Self::parse_destination(job) {
            Ok(dest) => dest,
            Err(verdict) => return verdict,
        };
        let auth = match self.resolve_auth(job).await {
            Ok(auth) => auth,
            Err(verdict) => return verdict,
        };
        let started = Instant::now();
        match self.check_already_posted(&dest, &auth, job).await {
            Ok(true) => {
                log_delivered(
                    P::PROVIDER.id(),
                    &job.workspace_id,
                    "repeat_deduped",
                    elapsed_ms(started),
                );
                Verdict::Delivered
            }
            Ok(false) => self.post_comment(&dest, &auth, job, "repeat").await,
            Err(verdict) => verdict,
        }
    }
}

#[cfg(test)]
#[path = "comment_tests.rs"]
mod tests;
