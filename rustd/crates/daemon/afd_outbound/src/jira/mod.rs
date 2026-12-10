//! Outbound Jira Cloud issue comment poster (`M269_002` §2).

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
use crate::token::{OutboundAuth, TokenLookup, TokenSource};

/// Production Atlassian API gateway origin.
pub const JIRA_API_BASE: &str = "https://api.atlassian.com";

#[derive(Debug, Deserialize)]
struct Destination {
    issue_key: String,
    #[serde(default)]
    cloud_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommentPage {
    start_at: usize,
    total: usize,
    comments: Vec<serde_json::Value>,
}

/// Posts settled fleet answers as Jira Cloud REST v3 issue comments.
#[derive(Debug, Clone)]
pub struct JiraPoster<T = Grants> {
    tokens: T,
    http: reqwest::Client,
    api_base: String,
    post_deadline: Duration,
    check_deadline: Duration,
}

impl<T: TokenSource> JiraPoster<T> {
    /// Creates a Jira outbound poster pointing at `api_base`.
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
                "jira",
                job,
                "jira_destination_unreadable",
                Verdict::Permanent,
            ));
        };
        if dest.issue_key.trim().is_empty() {
            return Err(log_failed(
                "jira",
                job,
                "jira_destination_invalid",
                Verdict::Permanent,
            ));
        }
        Ok(dest)
    }

    async fn resolve_auth(&self, job: &Outgoing) -> Result<OutboundAuth, Verdict> {
        match self
            .tokens
            .resolve(&job.workspace_id, Provider::Jira, None)
            .await
        {
            TokenLookup::Ready(auth) => Ok(auth),
            TokenLookup::Retryable(reason) => {
                Err(log_failed("jira", job, reason, Verdict::Retryable))
            }
            TokenLookup::Permanent(reason) => {
                Err(log_failed("jira", job, reason, Verdict::Permanent))
            }
        }
    }

    fn comment_url(&self, cloud_id: &str, issue_key: &str) -> String {
        format!(
            "{}/ex/jira/{cloud_id}/rest/api/3/issue/{issue_key}/comment",
            self.api_base
        )
    }

    async fn already_posted(
        &self,
        cloud_id: &str,
        issue_key: &str,
        auth: &OutboundAuth,
        job: &Outgoing,
    ) -> Result<bool, Verdict> {
        let deadline = Instant::now() + self.check_deadline;
        let url = self.comment_url(cloud_id, issue_key);
        let mut start = 0;
        loop {
            let request = self
                .http
                .get(format!("{url}?startAt={start}&maxResults=100"))
                .bearer_auth(auth.token.expose())
                .header(http::header::ACCEPT, "application/json");
            let page: CommentPage = crate::marker::comment_page(request, deadline).await?;
            if page.start_at != start {
                return Err(Verdict::Retryable);
            }
            if page
                .comments
                .iter()
                .filter_map(|comment| comment.get("body"))
                .any(|body| contains_turn_marker(&body.to_string(), &job.turn_id))
            {
                return Ok(true);
            }
            start += page.comments.len();
            if start >= page.total {
                return Ok(false);
            }
            if page.comments.is_empty() {
                return Err(Verdict::Retryable);
            }
        }
    }

    async fn post_comment(
        &self,
        cloud_id: &str,
        issue_key: &str,
        auth: &OutboundAuth,
        job: &Outgoing,
        attempt: &'static str,
    ) -> Verdict {
        let started = Instant::now();
        let text = append_turn_marker(&job.answer, &job.turn_id);
        let payload = serde_json::to_vec(&json!({
            "body": {
                "version": 1,
                "type": "doc",
                "content": [{
                    "type": "paragraph",
                    "content": [{ "type": "text", "text": text }]
                }]
            }
        }))
        .unwrap_or_default();
        let response = self
            .http
            .post(self.comment_url(cloud_id, issue_key))
            .bearer_auth(auth.token.expose())
            .header(http::header::ACCEPT, "application/json")
            .header(http::header::CONTENT_TYPE, "application/json")
            .timeout(self.post_deadline)
            .body(payload)
            .send()
            .await;
        let Ok(response) = response else {
            return log_failed(
                "jira",
                job,
                "jira_post_transport_failed",
                Verdict::Retryable,
            );
        };
        let status = response.status().as_u16();
        let verdict = classify_http_status(status);
        if verdict == Verdict::Delivered {
            log_delivered("jira", &job.workspace_id, attempt, elapsed_ms(started));
            return Verdict::Delivered;
        }
        log_failed("jira", job, "jira_post_http_rejected", verdict)
    }
}

impl<T: TokenSource> Deliver for JiraPoster<T> {
    async fn deliver(&self, job: &Outgoing) -> Verdict {
        let dest = match Self::parse_destination(job) {
            Ok(dest) => dest,
            Err(verdict) => return verdict,
        };
        let auth = match self.resolve_auth(job).await {
            Ok(auth) => auth,
            Err(verdict) => return verdict,
        };
        let Some(cloud_id) = dest.cloud_id.as_deref().or(auth.cloud_id.as_deref()) else {
            return log_failed("jira", job, "jira_cloud_id_missing", Verdict::Permanent);
        };
        self.post_comment(cloud_id, &dest.issue_key, &auth, job, "first")
            .await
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
        let Some(cloud_id) = dest.cloud_id.as_deref().or(auth.cloud_id.as_deref()) else {
            return log_failed("jira", job, "jira_cloud_id_missing", Verdict::Permanent);
        };
        let started = Instant::now();
        let seen = match self
            .already_posted(cloud_id, &dest.issue_key, &auth, job)
            .await
        {
            Ok(seen) => seen,
            Err(verdict) => return log_failed("jira", job, "jira_comment_check_failed", verdict),
        };
        if seen {
            log_delivered(
                "jira",
                &job.workspace_id,
                "repeat_deduped",
                elapsed_ms(started),
            );
            return Verdict::Delivered;
        }
        self.post_comment(cloud_id, &dest.issue_key, &auth, job, "repeat")
            .await
    }
}
