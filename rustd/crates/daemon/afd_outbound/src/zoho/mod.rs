//! Outbound Zoho Desk ticket comment poster (`M269_002` §2).

use std::time::{Duration, Instant};

use afd_connector::{Grants, Provider, webhook_reg};
use serde::Deserialize;
use serde_json::json;

use crate::delivery::Outgoing;
use crate::marker::{
    DEFAULT_CHECK_DEADLINE, DEFAULT_POST_DEADLINE, append_turn_marker, classify_http_status,
    contains_turn_marker, elapsed_ms, log_delivered, log_failed,
};
use crate::poster::{Deliver, Verdict};
use crate::token::{OutboundAuth, TokenLookup, TokenSource};

/// Default Zoho Desk API base.
pub const ZOHO_API_BASE: &str = webhook_reg::ZOHO_DEFAULT_API_BASE;

#[derive(Debug, Deserialize)]
struct Destination {
    ticket_id: String,
    #[serde(default)]
    org_id: Option<String>,
}

#[derive(Deserialize)]
struct Comments {
    data: Vec<Comment>,
}

#[derive(Deserialize)]
struct Comment {
    content: String,
}

/// Posts settled fleet answers as Zoho Desk ticket comments.
#[derive(Debug, Clone)]
pub struct ZohoPoster<T = Grants> {
    tokens: T,
    http: reqwest::Client,
    api_base_override: Option<String>,
    post_deadline: Duration,
    check_deadline: Duration,
}

impl<T: TokenSource> ZohoPoster<T> {
    /// Creates a Zoho Desk outbound poster. When `api_base_override` is `None`,
    /// uses the regional `api_domain` stored on the workspace grant (defaulting
    /// to `https://desk.zoho.com`).
    #[must_use]
    pub fn new(tokens: T, http: reqwest::Client, api_base_override: Option<String>) -> Self {
        Self {
            tokens,
            http,
            api_base_override: api_base_override.map(|u| u.trim_end_matches('/').to_owned()),
            post_deadline: DEFAULT_POST_DEADLINE,
            check_deadline: DEFAULT_CHECK_DEADLINE,
        }
    }

    fn parse_destination(job: &Outgoing) -> Result<Destination, Verdict> {
        let Ok(dest) = serde_json::from_str::<Destination>(&job.destination) else {
            return Err(log_failed(
                "zoho",
                job,
                "zoho_destination_unreadable",
                Verdict::Permanent,
            ));
        };
        if dest.ticket_id.trim().is_empty() {
            return Err(log_failed(
                "zoho",
                job,
                "zoho_destination_invalid",
                Verdict::Permanent,
            ));
        }
        Ok(dest)
    }

    async fn resolve_auth(&self, job: &Outgoing) -> Result<OutboundAuth, Verdict> {
        match self
            .tokens
            .resolve(&job.workspace_id, Provider::Zoho, None)
            .await
        {
            TokenLookup::Ready(auth) => Ok(auth),
            TokenLookup::Retryable(reason) => {
                Err(log_failed("zoho", job, reason, Verdict::Retryable))
            }
            TokenLookup::Permanent(reason) => {
                Err(log_failed("zoho", job, reason, Verdict::Permanent))
            }
        }
    }

    fn comments_url(&self, auth: &OutboundAuth, ticket_id: &str) -> String {
        let base = self
            .api_base_override
            .as_deref()
            .or(auth.api_base.as_deref())
            .unwrap_or(ZOHO_API_BASE)
            .trim_end_matches('/');
        format!("{base}/api/v1/tickets/{ticket_id}/comments")
    }

    async fn already_posted(
        &self,
        ticket_id: &str,
        org_id: Option<&str>,
        auth: &OutboundAuth,
        job: &Outgoing,
    ) -> Result<bool, Verdict> {
        let url = format!("{}?limit=25", self.comments_url(auth, ticket_id));
        let mut req = self
            .http
            .get(&url)
            .header(
                http::header::AUTHORIZATION,
                format!("Zoho-oauthtoken {}", auth.token.expose()),
            )
            .header(http::header::ACCEPT, "application/json")
            .timeout(self.check_deadline);
        if let Some(org) = org_id {
            req = req.header("orgId", org);
        }
        let page: Option<Comments> =
            crate::marker::optional_comment_page(req, Instant::now() + self.check_deadline).await?;
        Ok(page.is_some_and(|page| {
            page.data
                .iter()
                .any(|comment| contains_turn_marker(&comment.content, &job.turn_id))
        }))
    }

    async fn post_comment(
        &self,
        ticket_id: &str,
        org_id: Option<&str>,
        auth: &OutboundAuth,
        job: &Outgoing,
        attempt: &'static str,
    ) -> Verdict {
        let started = Instant::now();
        let content = append_turn_marker(&job.answer, &job.turn_id);
        let payload = serde_json::to_vec(&json!({
            "content": content,
            "isPublic": false,
        }))
        .unwrap_or_default();
        let mut req = self
            .http
            .post(self.comments_url(auth, ticket_id))
            .header(
                http::header::AUTHORIZATION,
                format!("Zoho-oauthtoken {}", auth.token.expose()),
            )
            .header(http::header::CONTENT_TYPE, "application/json")
            .timeout(self.post_deadline)
            .body(payload);
        if let Some(org) = org_id {
            req = req.header("orgId", org);
        }
        let Ok(response) = req.send().await else {
            return log_failed(
                "zoho",
                job,
                "zoho_post_transport_failed",
                Verdict::Retryable,
            );
        };
        let status = response.status().as_u16();
        let verdict = classify_http_status(status);
        if verdict == Verdict::Delivered {
            log_delivered("zoho", &job.workspace_id, attempt, elapsed_ms(started));
            return Verdict::Delivered;
        }
        log_failed("zoho", job, "zoho_post_http_rejected", verdict)
    }
}

impl<T: TokenSource> Deliver for ZohoPoster<T> {
    async fn deliver(&self, job: &Outgoing) -> Verdict {
        let dest = match Self::parse_destination(job) {
            Ok(dest) => dest,
            Err(verdict) => return verdict,
        };
        let auth = match self.resolve_auth(job).await {
            Ok(auth) => auth,
            Err(verdict) => return verdict,
        };
        let org_id = dest.org_id.as_deref().or(auth.org_id.as_deref());
        self.post_comment(&dest.ticket_id, org_id, &auth, job, "first")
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
        let org_id = dest.org_id.as_deref().or(auth.org_id.as_deref());
        let started = Instant::now();
        let seen = match self
            .already_posted(&dest.ticket_id, org_id, &auth, job)
            .await
        {
            Ok(seen) => seen,
            Err(verdict) => return log_failed("zoho", job, "zoho_comment_check_failed", verdict),
        };
        if seen {
            log_delivered(
                "zoho",
                &job.workspace_id,
                "repeat_deduped",
                elapsed_ms(started),
            );
            return Verdict::Delivered;
        }
        self.post_comment(&dest.ticket_id, org_id, &auth, job, "repeat")
            .await
    }
}
