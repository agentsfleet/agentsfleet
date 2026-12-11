//! Jira Cloud and Zoho Desk [`CommentProtocol`] descriptors.

use af_core::id::Uuid7;
use afd_connector::{Grants, Provider, webhook_reg};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::comment::{CommentPoster, CommentProtocol, PageScan};
use crate::marker::contains_turn_marker;
use crate::poster::Verdict;
use crate::token::{OutboundAuth, TokenSource};

/// Production Atlassian API gateway origin.
pub const JIRA_API_BASE: &str = "https://api.atlassian.com";
/// Default Zoho Desk API base.
pub const ZOHO_API_BASE: &str = webhook_reg::ZOHO_DEFAULT_API_BASE;

const JIRA_PAGE_SIZE: usize = 100;

/// Outbound Jira Cloud issue comment poster.
pub type JiraPoster<T = Grants> = CommentPoster<JiraProtocol, T>;
/// Outbound Zoho Desk ticket comment poster.
pub type ZohoPoster<T = Grants> = CommentPoster<ZohoProtocol, T>;

/// Jira Cloud REST v3 issue comment protocol.
#[derive(Debug, Clone)]
pub struct JiraProtocol {
    api_base: String,
}

/// Parsed JSON destination for a Jira Cloud issue comment reply.
#[derive(Debug, Deserialize)]
pub struct JiraDestination {
    issue_key: String,
    #[serde(default)]
    cloud_id: Option<String>,
}

impl JiraProtocol {
    fn comment_url(
        &self,
        dest: &JiraDestination,
        auth: &OutboundAuth,
    ) -> Result<String, &'static str> {
        let cloud_id = dest
            .cloud_id
            .as_deref()
            .or(auth.cloud_id.as_deref())
            .ok_or("jira_cloud_id_missing")?;
        Ok(format!(
            "{}/ex/jira/{cloud_id}/rest/api/3/issue/{}/comment",
            self.api_base, dest.issue_key
        ))
    }
}

impl CommentProtocol for JiraProtocol {
    const PROVIDER: Provider = Provider::Jira;
    type Destination = JiraDestination;

    fn validate_destination(dest: &Self::Destination) -> bool {
        !dest.issue_key.trim().is_empty()
    }

    fn build_check_page(
        &self,
        http: &reqwest::Client,
        dest: &Self::Destination,
        auth: &OutboundAuth,
        offset: usize,
    ) -> Result<reqwest::RequestBuilder, &'static str> {
        let url = format!(
            "{}?maxResults={JIRA_PAGE_SIZE}&startAt={offset}",
            self.comment_url(dest, auth)?
        );
        Ok(http
            .get(url)
            .bearer_auth(auth.token.expose())
            .header(http::header::ACCEPT, "application/json"))
    }

    fn scan_check_page(&self, body: Option<&Value>, turn_id: &Uuid7, offset: usize) -> PageScan {
        let Some(root) = body else {
            return PageScan::Failed("jira_check_unreadable", Verdict::Retryable);
        };
        let Some(comments) = root.get("comments").and_then(Value::as_array) else {
            return PageScan::Failed("jira_check_unreadable", Verdict::Retryable);
        };
        if comments
            .iter()
            .any(|comment| contains_turn_marker(&comment.to_string(), turn_id))
        {
            return PageScan::Found;
        }
        let total = root
            .get("total")
            .and_then(Value::as_u64)
            .and_then(|value| usize::try_from(value).ok())
            .unwrap_or(0);
        let next = offset.saturating_add(comments.len());
        if comments.is_empty() || next >= total {
            PageScan::Absent
        } else {
            PageScan::Next(next)
        }
    }

    fn build_post(
        &self,
        http: &reqwest::Client,
        dest: &Self::Destination,
        auth: &OutboundAuth,
        marked_body: &str,
    ) -> Result<reqwest::RequestBuilder, &'static str> {
        let payload = serde_json::to_vec(&json!({
            "body": {
                "version": 1,
                "type": "doc",
                "content": [{
                    "type": "paragraph",
                    "content": [{ "type": "text", "text": marked_body }]
                }]
            }
        }))
        .unwrap_or_default();
        Ok(http
            .post(self.comment_url(dest, auth)?)
            .bearer_auth(auth.token.expose())
            .header(http::header::ACCEPT, "application/json")
            .header(http::header::CONTENT_TYPE, "application/json")
            .body(payload))
    }
}

impl<T: TokenSource> JiraPoster<T> {
    /// Creates a Jira outbound poster pointing at `api_base`.
    #[must_use]
    pub fn new(tokens: T, http: reqwest::Client, api_base: impl Into<String>) -> Self {
        Self::with_protocol(
            JiraProtocol {
                api_base: api_base.into().trim_end_matches('/').to_owned(),
            },
            tokens,
            http,
        )
    }
}

#[cfg(test)]
impl JiraProtocol {
    pub(super) fn for_test(api_base: &str) -> Self {
        Self {
            api_base: api_base.to_owned(),
        }
    }
}

#[cfg(test)]
impl ZohoProtocol {
    pub(super) const fn for_test() -> Self {
        Self {
            api_base_override: None,
        }
    }
}

/// Zoho Desk ticket comment protocol.
#[derive(Debug, Clone)]
pub struct ZohoProtocol {
    api_base_override: Option<String>,
}

/// Parsed JSON destination for a Zoho Desk ticket comment reply.
#[derive(Debug, Deserialize)]
pub struct ZohoDestination {
    ticket_id: String,
    #[serde(default)]
    org_id: Option<String>,
}

impl ZohoProtocol {
    fn comments_url(&self, auth: &OutboundAuth, ticket_id: &str) -> String {
        let base = self
            .api_base_override
            .as_deref()
            .or(auth.api_base.as_deref())
            .unwrap_or(ZOHO_API_BASE)
            .trim_end_matches('/');
        format!("{base}/api/v1/tickets/{ticket_id}/comments")
    }

    fn with_headers(
        req: reqwest::RequestBuilder,
        dest: &ZohoDestination,
        auth: &OutboundAuth,
    ) -> reqwest::RequestBuilder {
        let req = req.header(
            http::header::AUTHORIZATION,
            format!("Zoho-oauthtoken {}", auth.token.expose()),
        );
        match dest.org_id.as_deref().or(auth.org_id.as_deref()) {
            Some(org) => req.header("orgId", org),
            None => req,
        }
    }
}

impl CommentProtocol for ZohoProtocol {
    const PROVIDER: Provider = Provider::Zoho;
    type Destination = ZohoDestination;

    fn validate_destination(dest: &Self::Destination) -> bool {
        !dest.ticket_id.trim().is_empty()
    }

    fn build_check_page(
        &self,
        http: &reqwest::Client,
        dest: &Self::Destination,
        auth: &OutboundAuth,
        _offset: usize,
    ) -> Result<reqwest::RequestBuilder, &'static str> {
        let url = format!("{}?limit=25", self.comments_url(auth, &dest.ticket_id));
        Ok(Self::with_headers(
            http.get(url)
                .header(http::header::ACCEPT, "application/json"),
            dest,
            auth,
        ))
    }

    fn scan_check_page(&self, body: Option<&Value>, turn_id: &Uuid7, _offset: usize) -> PageScan {
        let Some(root) = body else {
            // HTTP 204 No Content acknowledges an empty Zoho Desk comment thread.
            return PageScan::Absent;
        };
        let Some(items) = root.get("data").and_then(Value::as_array) else {
            return PageScan::Failed("zoho_check_unreadable", Verdict::Retryable);
        };
        if items.iter().any(|item| {
            item.get("content")
                .and_then(Value::as_str)
                .is_some_and(|text| contains_turn_marker(text, turn_id))
        }) {
            PageScan::Found
        } else {
            PageScan::Absent
        }
    }

    fn build_post(
        &self,
        http: &reqwest::Client,
        dest: &Self::Destination,
        auth: &OutboundAuth,
        marked_body: &str,
    ) -> Result<reqwest::RequestBuilder, &'static str> {
        let payload = serde_json::to_vec(&json!({
            "content": marked_body,
            "isPublic": false,
        }))
        .unwrap_or_default();
        Ok(Self::with_headers(
            http.post(self.comments_url(auth, &dest.ticket_id))
                .header(http::header::CONTENT_TYPE, "application/json")
                .body(payload),
            dest,
            auth,
        ))
    }
}

impl<T: TokenSource> ZohoPoster<T> {
    /// Creates a Zoho Desk outbound poster using `api_base_override` or the grant's regional base.
    #[must_use]
    pub fn new(tokens: T, http: reqwest::Client, api_base_override: Option<String>) -> Self {
        Self::with_protocol(
            ZohoProtocol {
                api_base_override: api_base_override.map(|u| u.trim_end_matches('/').to_owned()),
            },
            tokens,
            http,
        )
    }
}
