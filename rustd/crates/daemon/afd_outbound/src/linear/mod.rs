//! Outbound Linear issue comment poster (`M269_002` §2).

use std::time::{Duration, Instant};

use afd_connector::{Grants, Provider};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::delivery::Outgoing;
use crate::marker::{
    DEFAULT_CHECK_DEADLINE, DEFAULT_POST_DEADLINE, append_turn_marker, classify_http_status,
    contains_turn_marker, elapsed_ms, log_delivered, log_failed,
};
use crate::poster::{Deliver, Verdict};
use crate::token::{TokenLookup, TokenSource};

/// Production Linear GraphQL API base.
pub const LINEAR_API_BASE: &str = "https://api.linear.app";

const MUTATION_COMMENT_CREATE: &str = "mutation CommentCreate($issueId: String!, $body: String!) { \
       commentCreate(input: { issueId: $issueId, body: $body }) { success } \
     }";

const QUERY_ISSUE_COMMENTS: &str = "query IssueComments($issueId: String!) { \
       issue(id: $issueId) { comments(last: 25) { nodes { body } } } \
     }";

#[derive(Debug, Deserialize)]
struct Destination {
    issue_id: String,
}

/// Posts settled fleet answers as comments on a Linear issue.
#[derive(Debug, Clone)]
pub struct LinearPoster<T = Grants> {
    tokens: T,
    http: reqwest::Client,
    api_base: String,
    post_deadline: Duration,
    check_deadline: Duration,
}

impl<T: TokenSource> LinearPoster<T> {
    /// Creates a Linear outbound poster pointing at `api_base`.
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
                "linear",
                job,
                "linear_destination_unreadable",
                Verdict::Permanent,
            ));
        };
        if dest.issue_id.trim().is_empty() {
            return Err(log_failed(
                "linear",
                job,
                "linear_destination_invalid",
                Verdict::Permanent,
            ));
        }
        Ok(dest)
    }

    async fn resolve_token(
        &self,
        job: &Outgoing,
    ) -> Result<af_crypto::secret::SecretString, Verdict> {
        match self
            .tokens
            .resolve(&job.workspace_id, Provider::Linear, None)
            .await
        {
            TokenLookup::Ready(auth) => Ok(auth.token),
            TokenLookup::Retryable(reason) => {
                Err(log_failed("linear", job, reason, Verdict::Retryable))
            }
            TokenLookup::Permanent(reason) => {
                Err(log_failed("linear", job, reason, Verdict::Permanent))
            }
        }
    }

    fn graphql_url(&self) -> String {
        format!("{}/graphql", self.api_base)
    }

    async fn already_posted(
        &self,
        dest: &Destination,
        token: &af_crypto::secret::SecretString,
        job: &Outgoing,
    ) -> Result<bool, Verdict> {
        let request = self
            .http
            .post(self.graphql_url())
            .bearer_auth(token.expose())
            .json(&json!({
                "query": QUERY_ISSUE_COMMENTS, "variables": { "issueId": dest.issue_id },
            }));
        let page: Value =
            crate::marker::comment_page(request, Instant::now() + self.check_deadline).await?;
        if page
            .get("errors")
            .and_then(Value::as_array)
            .is_some_and(|errors| !errors.is_empty())
        {
            return Err(Verdict::Retryable);
        }
        let nodes = page
            .pointer("/data/issue/comments/nodes")
            .and_then(Value::as_array)
            .ok_or(Verdict::Retryable)?;
        for node in nodes {
            let body = node
                .get("body")
                .and_then(Value::as_str)
                .ok_or(Verdict::Retryable)?;
            if contains_turn_marker(body, &job.turn_id) {
                return Ok(true);
            }
        }
        Ok(false)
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
        let payload = serde_json::to_vec(&json!({
            "query": MUTATION_COMMENT_CREATE,
            "variables": { "issueId": dest.issue_id, "body": body_text },
        }))
        .unwrap_or_default();
        let response = self
            .http
            .post(self.graphql_url())
            .bearer_auth(token.expose())
            .header(http::header::CONTENT_TYPE, "application/json")
            .timeout(self.post_deadline)
            .body(payload)
            .send()
            .await;
        let Ok(response) = response else {
            return log_failed(
                "linear",
                job,
                "linear_post_transport_failed",
                Verdict::Retryable,
            );
        };
        let status = response.status().as_u16();
        let http_verdict = classify_http_status(status);
        if http_verdict != Verdict::Delivered {
            return log_failed("linear", job, "linear_post_http_rejected", http_verdict);
        }
        let body = response.text().await.unwrap_or_default();
        if let Ok(parsed) = serde_json::from_str::<Value>(&body)
            && parsed
                .get("errors")
                .and_then(Value::as_array)
                .is_some_and(|errors| !errors.is_empty())
        {
            return log_failed("linear", job, "linear_graphql_error", Verdict::Permanent);
        }
        log_delivered("linear", &job.workspace_id, attempt, elapsed_ms(started));
        Verdict::Delivered
    }
}

impl<T: TokenSource> Deliver for LinearPoster<T> {
    async fn deliver(&self, job: &Outgoing) -> Verdict {
        let dest = match Self::parse_destination(job) {
            Ok(dest) => dest,
            Err(verdict) => return verdict,
        };
        let token = match self.resolve_token(job).await {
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
        let token = match self.resolve_token(job).await {
            Ok(token) => token,
            Err(verdict) => return verdict,
        };
        let started = Instant::now();
        let seen = match self.already_posted(&dest, &token, job).await {
            Ok(seen) => seen,
            Err(verdict) => {
                return log_failed("linear", job, "linear_comment_check_failed", verdict);
            }
        };
        if seen {
            log_delivered(
                "linear",
                &job.workspace_id,
                "repeat_deduped",
                elapsed_ms(started),
            );
            return Verdict::Delivered;
        }
        self.post_comment(&dest, &token, job, "repeat").await
    }
}
