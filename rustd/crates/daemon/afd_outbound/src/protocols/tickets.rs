//! Jira Cloud and Zoho Desk [`CommentProtocol`] descriptors.

use af_core::id::Uuid7;
use afd_connector::{Grants, Provider, webhook_reg};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{PAGE_SIZE, is_safe_segment};
use crate::comment::{CommentPoster, CommentProtocol, PageScan};
use crate::marker::contains_turn_marker;
use crate::poster::Verdict;
use crate::token::{OutboundAuth, TokenSource};

/// Production Atlassian API gateway origin.
pub const JIRA_API_BASE: &str = "https://api.atlassian.com";
/// Default Zoho Desk API base.
pub const ZOHO_API_BASE: &str = webhook_reg::ZOHO_DEFAULT_API_BASE;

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
        let cloud_id = match (auth.cloud_id.as_deref(), dest.cloud_id.as_deref()) {
            (Some(bound), Some(given)) if bound != given => return Err("jira_cloud_id_mismatch"),
            (Some(bound), _) => bound,
            (None, Some(given)) => given,
            (None, None) => return Err("jira_cloud_id_missing"),
        };
        if !is_safe_cloud_id(cloud_id) {
            return Err("jira_cloud_id_invalid");
        }
        Ok(format!(
            "{}/ex/jira/{cloud_id}/rest/api/3/issue/{}/comment",
            self.api_base, dest.issue_key
        ))
    }
}

impl CommentProtocol for JiraProtocol {
    const PROVIDER: Provider = Provider::Jira;
    type Destination = JiraDestination;
    /// How many comments came before.
    type Page = usize;

    fn validate_destination(dest: &Self::Destination) -> bool {
        is_valid_jira_issue_key(&dest.issue_key)
            && dest.cloud_id.as_deref().is_none_or(is_safe_cloud_id)
    }

    fn build_check_page(
        &self,
        http: &reqwest::Client,
        dest: &Self::Destination,
        auth: &OutboundAuth,
        page: &usize,
    ) -> Result<reqwest::RequestBuilder, &'static str> {
        let url = format!(
            "{}?orderBy=-created&maxResults={PAGE_SIZE}&startAt={page}",
            self.comment_url(dest, auth)?
        );
        Ok(http
            .get(url)
            .bearer_auth(auth.token.expose())
            .header(http::header::ACCEPT, "application/json"))
    }

    fn scan_check_page(
        &self,
        body: Option<&Value>,
        turn_id: &Uuid7,
        page: &usize,
    ) -> PageScan<usize> {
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
        let Some(total) = root
            .get("total")
            .and_then(Value::as_u64)
            .and_then(|value| usize::try_from(value).ok())
        else {
            return PageScan::Failed("jira_check_unreadable", Verdict::Retryable);
        };
        let next = page.saturating_add(comments.len());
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
    fn comments_url(&self, auth: &OutboundAuth, ticket_id: &str) -> Result<String, &'static str> {
        let base = if let Some(override_base) = self.api_base_override.as_deref() {
            override_base.trim_end_matches('/')
        } else if let Some(raw) = auth.api_base.as_deref() {
            let trimmed = raw.trim().trim_end_matches('/');
            let canonical = afd_connector::zoho::resolve_desk_base(Some(trimmed), None);
            if !canonical.eq_ignore_ascii_case(trimmed) {
                return Err("zoho_api_base_untrusted");
            }
            canonical
        } else {
            ZOHO_API_BASE.trim_end_matches('/')
        };
        Ok(format!("{base}/api/v1/tickets/{ticket_id}/comments"))
    }

    fn with_headers(
        req: reqwest::RequestBuilder,
        dest: &ZohoDestination,
        auth: &OutboundAuth,
    ) -> Result<reqwest::RequestBuilder, &'static str> {
        let req = req.header(
            http::header::AUTHORIZATION,
            format!("Zoho-oauthtoken {}", auth.token.expose()),
        );
        match dest.org_id.as_deref().or(auth.org_id.as_deref()) {
            Some(org) if is_safe_org_id(org) => Ok(req.header("orgId", org)),
            Some(_) => Err("zoho_org_id_invalid"),
            None => Ok(req),
        }
    }
}

impl CommentProtocol for ZohoProtocol {
    const PROVIDER: Provider = Provider::Zoho;
    type Destination = ZohoDestination;
    /// How many comments came before.
    type Page = usize;

    fn validate_destination(dest: &Self::Destination) -> bool {
        is_safe_segment(&dest.ticket_id) && dest.org_id.as_deref().is_none_or(is_safe_org_id)
    }

    fn build_check_page(
        &self,
        http: &reqwest::Client,
        dest: &Self::Destination,
        auth: &OutboundAuth,
        page: &usize,
    ) -> Result<reqwest::RequestBuilder, &'static str> {
        // The first page, where a reply just posted is, needs no offset.
        let from = if *page == 0 {
            String::new()
        } else {
            format!("&from={page}")
        };
        let url = format!(
            "{}?sortBy=-commentedTime&limit={PAGE_SIZE}{from}",
            self.comments_url(auth, &dest.ticket_id)?
        );
        Self::with_headers(
            http.get(url)
                .header(http::header::ACCEPT, "application/json"),
            dest,
            auth,
        )
    }

    fn scan_check_page(
        &self,
        body: Option<&Value>,
        turn_id: &Uuid7,
        page: &usize,
    ) -> PageScan<usize> {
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
        } else if items.len() < PAGE_SIZE {
            PageScan::Absent
        } else {
            PageScan::Next(page.saturating_add(items.len()))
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
        Self::with_headers(
            http.post(self.comments_url(auth, &dest.ticket_id)?)
                .header(http::header::CONTENT_TYPE, "application/json")
                .body(payload),
            dest,
            auth,
        )
    }
}

fn is_valid_jira_issue_key(key: &str) -> bool {
    let Some((project, number)) = key.split_once('-') else {
        return false;
    };
    let mut project_bytes = project.bytes();
    project_bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && project_bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && !number.is_empty()
        && number.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_safe_cloud_id(cloud_id: &str) -> bool {
    !cloud_id.is_empty()
        && cloud_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn is_safe_org_id(org_id: &str) -> bool {
    !org_id.is_empty()
        && org_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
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
