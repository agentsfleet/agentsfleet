//! Outbound GitHub pull-request / issue comment poster (`M269_002` §2).

use std::time::{Duration, Instant};

use afd_connector::{Grants, Provider};
use serde::Deserialize;
use serde_json::json;

use crate::delivery::Outgoing;
use crate::marker::{
    DEFAULT_CHECK_DEADLINE, DEFAULT_POST_DEADLINE, append_turn_marker, classify_http_status,
    contains_turn_marker, elapsed_ms, log_delivered, log_failed,
};
use crate::poster::{Deliver, Verdict};
use crate::token::{TokenLookup, TokenSource};

/// Production GitHub REST API origin.
pub const GITHUB_API_BASE: &str = "https://api.github.com";

const ACCEPT_GITHUB: &str = "application/vnd.github+json";
const USER_AGENT_VALUE: &str = "agentsfleet";

#[derive(Debug, Deserialize)]
struct Destination {
    repository: String,
    number: u64,
}

#[derive(Debug, Deserialize)]
struct CommentItem {
    #[serde(default)]
    body: String,
}

/// Posts settled fleet answers as comments on a GitHub pull request or issue.
#[derive(Debug, Clone)]
pub struct GitHubPoster<T = Grants> {
    tokens: T,
    http: reqwest::Client,
    api_base: String,
    post_deadline: Duration,
    check_deadline: Duration,
}

impl<T: TokenSource> GitHubPoster<T> {
    /// Creates a GitHub outbound poster pointing at `api_base`.
    #[must_use]
    pub fn new(tokens: T, http: reqwest::Client, api_base: impl Into<String>) -> Self {
        Self {
            tokens,
            http,
            api_base: api_base.into().trim_end_matches('/').to_owned(),
            post_deadline: DEFAULT_POST_DEADLINE,
            check_deadline: DEFAULT_CHECK_DEADLINE,
        }
    }

    fn parse_destination(job: &Outgoing) -> Result<Destination, Verdict> {
        let Ok(dest) = serde_json::from_str::<Destination>(&job.destination) else {
            return Err(log_failed(
                "github",
                job,
                "github_destination_unreadable",
                Verdict::Permanent,
            ));
        };
        if dest.repository.trim().is_empty() || dest.number == 0 {
            return Err(log_failed(
                "github",
                job,
                "github_destination_invalid",
                Verdict::Permanent,
            ));
        }
        Ok(dest)
    }

    async fn resolve_token(
        &self,
        job: &Outgoing,
        repo: &str,
    ) -> Result<af_crypto::secret::SecretString, Verdict> {
        match self
            .tokens
            .resolve(&job.workspace_id, Provider::GitHub, Some(repo))
            .await
        {
            TokenLookup::Ready(auth) => Ok(auth.token),
            TokenLookup::Retryable(reason) => {
                Err(log_failed("github", job, reason, Verdict::Retryable))
            }
            TokenLookup::Permanent(reason) => {
                Err(log_failed("github", job, reason, Verdict::Permanent))
            }
        }
    }

    fn comments_url(&self, dest: &Destination) -> String {
        format!(
            "{}/repos/{}/issues/{}/comments",
            self.api_base, dest.repository, dest.number
        )
    }

    async fn already_posted(
        &self,
        dest: &Destination,
        token: &af_crypto::secret::SecretString,
        job: &Outgoing,
    ) -> Result<bool, Verdict> {
        const PAGE_SIZE: usize = 100;
        let deadline = Instant::now() + self.check_deadline;
        let url = self.comments_url(dest);
        let mut page = 1_u64;
        loop {
            let request = self
                .http
                .get(format!("{url}?per_page={PAGE_SIZE}&page={page}"))
                .bearer_auth(token.expose())
                .header(http::header::ACCEPT, ACCEPT_GITHUB)
                .header(http::header::USER_AGENT, USER_AGENT_VALUE);
            let items: Vec<CommentItem> = crate::marker::comment_page(request, deadline).await?;
            if items
                .iter()
                .any(|item| contains_turn_marker(&item.body, &job.turn_id))
            {
                return Ok(true);
            }
            if items.len() < PAGE_SIZE {
                return Ok(false);
            }
            page += 1;
        }
    }

    async fn post_comment(
        &self,
        dest: &Destination,
        token: &af_crypto::secret::SecretString,
        job: &Outgoing,
        attempt: &'static str,
    ) -> Verdict {
        let started = Instant::now();
        let body_text = append_turn_marker(&job.answer, &job.turn_id);
        let payload = serde_json::to_vec(&json!({ "body": body_text })).unwrap_or_default();
        let response = self
            .http
            .post(self.comments_url(dest))
            .bearer_auth(token.expose())
            .header(http::header::ACCEPT, ACCEPT_GITHUB)
            .header(http::header::USER_AGENT, USER_AGENT_VALUE)
            .header(http::header::CONTENT_TYPE, "application/json")
            .timeout(self.post_deadline)
            .body(payload)
            .send()
            .await;
        let Ok(response) = response else {
            return log_failed(
                "github",
                job,
                "github_post_transport_failed",
                Verdict::Retryable,
            );
        };
        let status = response.status().as_u16();
        let verdict = classify_http_status(status);
        if verdict == Verdict::Delivered {
            log_delivered("github", &job.workspace_id, attempt, elapsed_ms(started));
            return Verdict::Delivered;
        }
        log_failed("github", job, "github_post_http_rejected", verdict)
    }
}

impl<T: TokenSource> Deliver for GitHubPoster<T> {
    async fn deliver(&self, job: &Outgoing) -> Verdict {
        let dest = match Self::parse_destination(job) {
            Ok(dest) => dest,
            Err(verdict) => return verdict,
        };
        let token = match self.resolve_token(job, &dest.repository).await {
            Ok(token) => token,
            Err(verdict) => return verdict,
        };
        self.post_comment(&dest, &token, job, "first").await
    }

    async fn redeliver(&self, job: &Outgoing) -> Verdict {
        let dest = match Self::parse_destination(job) {
            Ok(dest) => dest,
            Err(verdict) => return verdict,
        };
        let token = match self.resolve_token(job, &dest.repository).await {
            Ok(token) => token,
            Err(verdict) => return verdict,
        };
        let started = Instant::now();
        let seen = match self.already_posted(&dest, &token, job).await {
            Ok(seen) => seen,
            Err(verdict) => {
                return log_failed("github", job, "github_comment_check_failed", verdict);
            }
        };
        if seen {
            log_delivered(
                "github",
                &job.workspace_id,
                "repeat_deduped",
                elapsed_ms(started),
            );
            return Verdict::Delivered;
        }
        self.post_comment(&dest, &token, job, "repeat").await
    }
}
