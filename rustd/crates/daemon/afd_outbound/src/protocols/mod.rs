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
mod tests {
    use af_crypto::secret::SecretString;

    use super::*;

    #[test]
    fn github_and_linear_scanners_handle_malformed_empty_and_post_bodies() {
        let turn =
            Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e01").unwrap_or_else(|_| unreachable!());
        let gh = GitHubProtocol {
            api_base: GITHUB_API_BASE.into(),
        };
        assert!(matches!(
            gh.scan_check_page(None, &turn, &1),
            PageScan::Failed("github_check_unreadable", Verdict::Retryable)
        ));
        assert!(matches!(
            gh.scan_check_page(Some(&json!([])), &turn, &1),
            PageScan::Absent
        ));

        let lin = LinearProtocol {
            api_base: LINEAR_API_BASE.into(),
        };
        assert!(matches!(
            lin.scan_check_page(None, &turn, &None),
            PageScan::Failed("linear_check_unreadable", Verdict::Retryable)
        ));
        assert!(matches!(
            lin.scan_check_page(Some(&json!({"data":{}})), &turn, &None),
            PageScan::Failed("linear_check_unreadable", Verdict::Retryable)
        ));
        // A page that does not say whether another follows proves nothing.
        let unended = json!({"data":{"issue":{"comments":{"nodes":[]}}}});
        assert!(matches!(
            lin.scan_check_page(Some(&unended), &turn, &None),
            PageScan::Failed("linear_check_unreadable", Verdict::Retryable)
        ));
        assert_eq!(
            LinearProtocol::check_post_body(r#"{"data":{"commentCreate":{"success":true}}}"#),
            None
        );
        assert_eq!(
            LinearProtocol::check_post_body(r#"{"data":{"commentCreate":{"success":false}}}"#),
            Some(("linear_post_rejected", Verdict::Permanent))
        );
        assert_eq!(
            LinearProtocol::check_post_body("not json"),
            Some(("linear_post_unreadable", Verdict::Retryable))
        );
        assert_eq!(
            LinearProtocol::check_post_body(r#"{"errors":[{"message":"boom"}]}"#),
            Some(("linear_graphql_error", Verdict::Permanent))
        );
        assert_eq!(
            LinearProtocol::check_post_body(
                r#"{"errors":[{"extensions":{"code":"RATELIMITED"}}]}"#
            ),
            Some(("linear_graphql_error", Verdict::Retryable))
        );
    }

    #[test]
    fn jira_and_zoho_scanners_and_destination_guards_reject_injection()
    -> Result<(), Box<dyn std::error::Error>> {
        let turn = Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e01")?;
        let jira = JiraProtocol::for_test(JIRA_API_BASE);
        assert!(matches!(
            jira.scan_check_page(None, &turn, &0),
            PageScan::Failed("jira_check_unreadable", Verdict::Retryable)
        ));
        assert!(matches!(
            jira.scan_check_page(Some(&json!({"comments":[]})), &turn, &0),
            PageScan::Failed("jira_check_unreadable", Verdict::Retryable)
        ));
        assert!(matches!(
            jira.scan_check_page(Some(&json!({"comments":[],"total":0})), &turn, &0),
            PageScan::Absent
        ));

        assert!(!GitHubProtocol::validate_destination(&GitHubDestination {
            repository: "org/../admin".into(),
            number: 1,
        }));
        assert!(GitHubProtocol::validate_destination(&GitHubDestination {
            repository: "acme/app-1.0".into(),
            number: 7,
        }));

        let zoho = ZohoProtocol::for_test();
        let auth = OutboundAuth {
            token: SecretString::new("t".into()),
            cloud_id: None,
            org_id: None,
            api_base: None,
        };
        let dest: ZohoDestination = serde_json::from_str(r#"{"ticket_id":"42"}"#)?;
        #[expect(
            clippy::disallowed_methods,
            reason = "unit test inspects a built request without sending"
        )]
        let client = reqwest::Client::new();
        assert!(
            zoho.build_check_page(&client, &dest, &auth, &0)
                .err()
                .is_none()
        );
        assert!(matches!(
            zoho.scan_check_page(Some(&json!({"data":[{"content":"other"}]})), &turn, &0),
            PageScan::Absent
        ));
        let make_auth =
            |api_base: Option<&str>, org_id: Option<&str>, cloud_id: Option<&str>| OutboundAuth {
                token: SecretString::new("t".into()),
                api_base: api_base.map(str::to_owned),
                org_id: org_id.map(str::to_owned),
                cloud_id: cloud_id.map(str::to_owned),
            };
        let evil_auth = make_auth(Some("https://evil.example"), None, None);
        assert_eq!(
            zoho.build_check_page(&client, &dest, &evil_auth, &0).err(),
            Some("zoho_api_base_untrusted")
        );
        let trusted_auth = make_auth(Some("https://desk.zoho.com/"), Some("bad org"), None);
        assert_eq!(
            zoho.build_check_page(&client, &dest, &trusted_auth, &0)
                .err(),
            Some("zoho_org_id_invalid")
        );
        let jdest: JiraDestination =
            serde_json::from_value(json!({"issue_key": "ENG-1", "cloud_id": "cid-a"}))?;
        let mismatch = make_auth(None, None, Some("cid-b"));
        assert_eq!(
            jira.build_check_page(&client, &jdest, &mismatch, &0).err(),
            Some("jira_cloud_id_mismatch")
        );
        assert!(
            jira.build_check_page(&client, &jdest, &auth, &0)
                .err()
                .is_none()
        );
        let no_cid: JiraDestination = serde_json::from_value(json!({"issue_key": "ENG-1"}))?;
        assert_eq!(
            jira.build_check_page(&client, &no_cid, &auth, &0).err(),
            Some("jira_cloud_id_missing")
        );
        let bad_cid: JiraDestination =
            serde_json::from_value(json!({"issue_key": "ENG-1", "cloud_id": "../bad"}))?;
        assert_eq!(
            jira.build_check_page(&client, &bad_cid, &auth, &0).err(),
            Some("jira_cloud_id_invalid")
        );
        Ok(())
    }
}
