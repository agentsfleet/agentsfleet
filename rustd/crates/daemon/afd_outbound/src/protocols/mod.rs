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
const GITHUB_PAGE_SIZE: usize = 100;
const MUTATION_COMMENT_CREATE: &str = "mutation CommentCreate($issueId: String!, $body: String!) { \
       commentCreate(input: { issueId: $issueId, body: $body }) { success } }";
const QUERY_ISSUE_COMMENTS: &str = "query IssueComments($issueId: String!) { \
       issue(id: $issueId) { comments(last: 25) { nodes { body } } } }";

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

    fn validate_destination(dest: &Self::Destination) -> bool {
        !dest.repository.trim().is_empty() && dest.number > 0
    }

    fn token_scope(dest: &Self::Destination) -> Option<&str> {
        Some(&dest.repository)
    }

    fn build_check_page(
        &self,
        http: &reqwest::Client,
        dest: &Self::Destination,
        auth: &OutboundAuth,
        offset: usize,
    ) -> Result<reqwest::RequestBuilder, &'static str> {
        let page = offset.saturating_add(1);
        let url = format!(
            "{}/repos/{}/issues/{}/comments?per_page={GITHUB_PAGE_SIZE}&page={page}",
            self.api_base, dest.repository, dest.number
        );
        Ok(http
            .get(url)
            .bearer_auth(auth.token.expose())
            .header(http::header::ACCEPT, ACCEPT_GITHUB)
            .header(http::header::USER_AGENT, USER_AGENT_VALUE))
    }

    fn scan_check_page(&self, body: Option<&Value>, turn_id: &Uuid7, offset: usize) -> PageScan {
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
        if items.len() < GITHUB_PAGE_SIZE {
            PageScan::Absent
        } else {
            PageScan::Next(offset.saturating_add(1))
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

    fn validate_destination(dest: &Self::Destination) -> bool {
        !dest.issue_id.trim().is_empty()
    }

    fn build_check_page(
        &self,
        http: &reqwest::Client,
        dest: &Self::Destination,
        auth: &OutboundAuth,
        _offset: usize,
    ) -> Result<reqwest::RequestBuilder, &'static str> {
        let payload = serde_json::to_vec(&json!({
            "query": QUERY_ISSUE_COMMENTS,
            "variables": { "issueId": dest.issue_id },
        }))
        .unwrap_or_default();
        Ok(http
            .post(format!("{}/graphql", self.api_base))
            .bearer_auth(auth.token.expose())
            .header(http::header::CONTENT_TYPE, "application/json")
            .body(payload))
    }

    fn scan_check_page(&self, body: Option<&Value>, turn_id: &Uuid7, _offset: usize) -> PageScan {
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
        let parsed = serde_json::from_str::<Value>(body).ok()?;
        let has_errors = parsed
            .get("errors")
            .and_then(Value::as_array)
            .is_some_and(|errors| !errors.is_empty());
        has_errors.then_some(("linear_graphql_error", Verdict::Permanent))
    }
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
mod tests {
    use af_crypto::secret::SecretString;

    use super::*;

    #[test]
    fn protocol_scanners_and_headers_handle_malformed_and_empty_pages() {
        let turn =
            Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e01").unwrap_or_else(|_| unreachable!());
        let gh = GitHubProtocol {
            api_base: GITHUB_API_BASE.into(),
        };
        assert!(matches!(
            gh.scan_check_page(None, &turn, 1),
            PageScan::Failed("github_check_unreadable", Verdict::Retryable)
        ));
        assert!(matches!(
            gh.scan_check_page(Some(&json!([])), &turn, 1),
            PageScan::Absent
        ));

        let lin = LinearProtocol {
            api_base: LINEAR_API_BASE.into(),
        };
        assert!(matches!(
            lin.scan_check_page(None, &turn, 0),
            PageScan::Failed("linear_check_unreadable", Verdict::Retryable)
        ));
        assert!(matches!(
            lin.scan_check_page(Some(&json!({"data":{}})), &turn, 0),
            PageScan::Failed("linear_check_unreadable", Verdict::Retryable)
        ));
        assert_eq!(
            LinearProtocol::check_post_body(r#"{"errors":[{"message":"boom"}]}"#),
            Some(("linear_graphql_error", Verdict::Permanent))
        );

        let jira = JiraProtocol::for_test(JIRA_API_BASE);
        assert!(matches!(
            jira.scan_check_page(None, &turn, 0),
            PageScan::Failed("jira_check_unreadable", Verdict::Retryable)
        ));
        assert!(matches!(
            jira.scan_check_page(Some(&json!({})), &turn, 0),
            PageScan::Failed("jira_check_unreadable", Verdict::Retryable)
        ));
        assert!(matches!(
            jira.scan_check_page(Some(&json!({"comments":[],"total":0})), &turn, 0),
            PageScan::Absent
        ));

        let zoho = ZohoProtocol::for_test();
        let auth = OutboundAuth {
            token: SecretString::new("t".into()),
            cloud_id: None,
            org_id: None,
            api_base: None,
        };
        let dest: ZohoDestination =
            serde_json::from_str(r#"{"ticket_id":"42"}"#).unwrap_or_else(|_| unreachable!());
        #[expect(
            clippy::disallowed_methods,
            reason = "unit test inspects a built request without sending"
        )]
        let client = reqwest::Client::new();
        let _req = zoho
            .build_check_page(&client, &dest, &auth, 0)
            .unwrap_or_else(|_| unreachable!());
        assert!(matches!(
            zoho.scan_check_page(Some(&json!({"data":[{"content":"other"}]})), &turn, 0),
            PageScan::Absent
        ));
    }
}
