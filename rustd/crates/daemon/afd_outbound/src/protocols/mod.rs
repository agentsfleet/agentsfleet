//! Compact [`CommentProtocol`] descriptors for GitHub, Jira, Linear, and Zoho Desk.

mod tickets;

use af_core::id::Uuid7;
use afd_connector::{Grants, Provider};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::comment::{CommentPoster, CommentProtocol, PageScan};
use crate::marker::contains_turn_marker;
use crate::poster::Verdict;
use crate::token::{OutboundAuth, TokenSource};

pub use self::tickets::{
    JIRA_API_BASE, JiraDestination, JiraPoster, JiraProtocol, ZOHO_API_BASE, ZohoDestination,
    ZohoPoster, ZohoProtocol,
};

/// Production GitHub REST API origin.
pub const GITHUB_API_BASE: &str = "https://api.github.com";
/// Production Linear GraphQL API base.
pub const LINEAR_API_BASE: &str = "https://api.linear.app";

const ACCEPT_GITHUB: &str = "application/vnd.github+json";
const USER_AGENT_VALUE: &str = "agentsfleet";
/// The most comments one page carries, at each of the four vendors.
// limit: CN05
const PAGE_SIZE: usize = 100;
const MUTATION_COMMENT_CREATE: &str = "mutation CommentCreate($issueId: String!, $body: String!) { \
       commentCreate(input: { issueId: $issueId, body: $body }) { success } }";
const QUERY_ISSUE_COMMENTS: &str = "query IssueComments($issueId: String!, $first: Int!, $after: String) { \
       issue(id: $issueId) { comments(first: $first, after: $after) { \
       nodes { body } pageInfo { hasNextPage endCursor } } } }";

/// Outbound GitHub issue/pull-request comment poster.
pub type GitHubPoster<T = Grants> = CommentPoster<GitHubProtocol, T>;
/// Outbound Linear issue comment poster.
pub type LinearPoster<T = Grants> = CommentPoster<LinearProtocol, T>;

/// GitHub pull-request / issue comment protocol.
#[derive(Debug, Clone)]
pub struct GitHubProtocol {
    api_base: String,
}

/// Parsed JSON destination for a GitHub issue/PR comment reply.
#[derive(Debug, Deserialize)]
pub struct GitHubDestination {
    repository: String,
    number: u64,
}

impl CommentProtocol for GitHubProtocol {
    const PROVIDER: Provider = Provider::GitHub;
    type Destination = GitHubDestination;
    /// How many full pages came before.
    type Page = usize;

    fn validate_destination(dest: &Self::Destination) -> bool {
        let Some((owner, repo)) = dest.repository.split_once('/') else {
            return false;
        };
        !repo.contains('/') && is_safe_segment(owner) && is_safe_segment(repo) && dest.number > 0
    }

    fn build_check_page(
        &self,
        http: &reqwest::Client,
        dest: &Self::Destination,
        auth: &OutboundAuth,
        page: &usize,
    ) -> Result<reqwest::RequestBuilder, &'static str> {
        let page = page.saturating_add(1);
        let url = format!(
            "{}/repos/{}/issues/{}/comments?per_page={PAGE_SIZE}&page={page}",
            self.api_base, dest.repository, dest.number
        );
        Ok(http
            .get(url)
            .bearer_auth(auth.token.expose())
            .header(http::header::ACCEPT, ACCEPT_GITHUB)
            .header(http::header::USER_AGENT, USER_AGENT_VALUE))
    }

    fn scan_check_page(
        &self,
        body: Option<&Value>,
        turn_id: &Uuid7,
        page: &usize,
    ) -> PageScan<usize> {
        let Some(items) = body.and_then(Value::as_array) else {
            return PageScan::Failed("github_check_unreadable", Verdict::Retryable);
        };
        if items.iter().any(|item| {
            item.get("body")
                .and_then(Value::as_str)
                .is_some_and(|text| contains_turn_marker(text, turn_id))
        }) {
            return PageScan::Found;
        }
        if items.len() < PAGE_SIZE {
            PageScan::Absent
        } else {
            PageScan::Next(page.saturating_add(1))
        }
    }

    fn build_post(
        &self,
        http: &reqwest::Client,
        dest: &Self::Destination,
        auth: &OutboundAuth,
        marked_body: &str,
    ) -> Result<reqwest::RequestBuilder, &'static str> {
        let url = format!(
            "{}/repos/{}/issues/{}/comments",
            self.api_base, dest.repository, dest.number
        );
        let payload = serde_json::to_vec(&json!({ "body": marked_body })).unwrap_or_default();
        Ok(http
            .post(url)
            .bearer_auth(auth.token.expose())
            .header(http::header::ACCEPT, ACCEPT_GITHUB)
            .header(http::header::USER_AGENT, USER_AGENT_VALUE)
            .header(http::header::CONTENT_TYPE, "application/json")
            .body(payload))
    }
}

impl<T: TokenSource> GitHubPoster<T> {
    /// Creates a GitHub outbound poster pointing at `api_base`.
    #[must_use]
    pub fn new(tokens: T, http: reqwest::Client, api_base: impl Into<String>) -> Self {
        Self::with_protocol(
            GitHubProtocol {
                api_base: api_base.into().trim_end_matches('/').to_owned(),
            },
            tokens,
            http,
        )
    }
}

/// Linear GraphQL issue comment protocol.
#[derive(Debug, Clone)]
pub struct LinearProtocol {
    api_base: String,
}

/// Parsed JSON destination for a Linear issue comment reply.
#[derive(Debug, Deserialize)]
pub struct LinearDestination {
    issue_id: String,
}

impl CommentProtocol for LinearProtocol {
    const PROVIDER: Provider = Provider::Linear;
    type Destination = LinearDestination;
    /// The cursor the page before ended with.
    type Page = Option<String>;

    fn validate_destination(dest: &Self::Destination) -> bool {
        !dest.issue_id.trim().is_empty()
    }

    fn build_check_page(
        &self,
        http: &reqwest::Client,
        dest: &Self::Destination,
        auth: &OutboundAuth,
        page: &Self::Page,
    ) -> Result<reqwest::RequestBuilder, &'static str> {
        let payload = serde_json::to_vec(&json!({
            "query": QUERY_ISSUE_COMMENTS,
            "variables": { "issueId": dest.issue_id, "first": PAGE_SIZE, "after": page },
        }))
        .unwrap_or_default();
        Ok(http
            .post(format!("{}/graphql", self.api_base))
            .bearer_auth(auth.token.expose())
            .header(http::header::CONTENT_TYPE, "application/json")
            .body(payload))
    }

    fn scan_check_page(
        &self,
        body: Option<&Value>,
        turn_id: &Uuid7,
        _page: &Self::Page,
    ) -> PageScan<Self::Page> {
        let Some(root) = body else {
            return PageScan::Failed("linear_check_unreadable", Verdict::Retryable);
        };
        let has_errors = root
            .get("errors")
            .and_then(Value::as_array)
            .is_some_and(|errors| !errors.is_empty());
        if has_errors {
            return PageScan::Failed("linear_check_graphql_error", Verdict::Retryable);
        }
        let Some(nodes) = root
            .pointer("/data/issue/comments/nodes")
            .and_then(Value::as_array)
        else {
            return PageScan::Failed("linear_check_unreadable", Verdict::Retryable);
        };
        if nodes.iter().any(|node| {
            node.get("body")
                .and_then(Value::as_str)
                .is_some_and(|text| contains_turn_marker(text, turn_id))
        }) {
            return PageScan::Found;
        }
        let info = |field| root.pointer(&format!("/data/issue/comments/pageInfo/{field}"));
        match (info("hasNextPage"), info("endCursor")) {
            (Some(Value::Bool(false)), _) => PageScan::Absent,
            (Some(Value::Bool(true)), Some(Value::String(end))) => {
                PageScan::Next(Some(end.clone()))
            }
            _ => PageScan::Failed("linear_check_unreadable", Verdict::Retryable),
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
            "query": MUTATION_COMMENT_CREATE,
            "variables": { "issueId": dest.issue_id, "body": marked_body },
        }))
        .unwrap_or_default();
        Ok(http
            .post(format!("{}/graphql", self.api_base))
            .bearer_auth(auth.token.expose())
            .header(http::header::CONTENT_TYPE, "application/json")
            .body(payload))
    }

    fn check_post_body(body: &str) -> Option<(&'static str, Verdict)> {
        let Ok(parsed) = serde_json::from_str::<Value>(body) else {
            return Some(("linear_post_unreadable", Verdict::Retryable));
        };
        if let Some(errors) = parsed.get("errors").and_then(Value::as_array)
            && !errors.is_empty()
        {
            let retryable = errors.iter().any(|entry| {
                matches!(
                    entry.pointer("/extensions/code").and_then(Value::as_str),
                    Some("RATELIMITED" | "INTERNAL_SERVER_ERROR")
                )
            });
            return Some((
                "linear_graphql_error",
                if retryable {
                    Verdict::Retryable
                } else {
                    Verdict::Permanent
                },
            ));
        }
        let succeeded = parsed.pointer("/data/commentCreate/success") == Some(&Value::Bool(true));
        (!succeeded).then_some(("linear_post_rejected", Verdict::Permanent))
    }
}

pub(super) fn is_safe_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && segment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

impl<T: TokenSource> LinearPoster<T> {
    /// Creates a Linear outbound poster pointing at `api_base`.
    #[must_use]
    pub fn new(tokens: T, http: reqwest::Client, api_base: impl Into<String>) -> Self {
        Self::with_protocol(
            LinearProtocol {
                api_base: api_base.into().trim_end_matches('/').to_owned(),
            },
            tokens,
            http,
        )
    }
}

#[cfg(test)]
mod tests;
