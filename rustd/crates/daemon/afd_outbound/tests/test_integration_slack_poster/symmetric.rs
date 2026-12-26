//! Integration proofs for `GitHubPoster`, `LinearPoster`, `JiraPoster`, and
//! `ZohoPoster` (`M269_002` §2 Dimensions 2.1 and 2.2).

use std::sync::{Arc, Mutex};

use af_core::test_util::trace::Capture;
use afd_app::Provider;
use afd_outbound::marker::format_turn_marker;
use afd_outbound::{
    Attempt, Deliver as _, GitHubPoster, JiraPoster, LinearPoster, Outgoing, Posters, Verdict,
    ZohoPoster, dispatch,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use super::fixture::Fixture;

#[derive(Debug, Clone)]
struct RecordedRequest {
    method: String,
    path: String,
    body: String,
}

#[derive(Debug, Default)]
struct MockState {
    requests: Vec<RecordedRequest>,
    comments: Vec<String>,
    post_status: u16,
    read_error: Option<(u16, String)>,
}

struct MockVendor {
    base_url: String,
    state: Arc<Mutex<MockState>>,
    handle: tokio::task::JoinHandle<()>,
}

impl MockVendor {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("loopback vendor binds");
        let addr = listener.local_addr().expect("loopback addr");
        let state = Arc::new(Mutex::new(MockState {
            requests: Vec::new(),
            comments: Vec::new(),
            post_status: 201,
            read_error: None,
        }));
        let shared = Arc::clone(&state);
        let handle = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let shared = Arc::clone(&shared);
                tokio::spawn(async move {
                    let mut buf = vec![0_u8; 16_384];
                    let Ok(n) = stream.read(&mut buf).await else {
                        return;
                    };
                    let raw = String::from_utf8_lossy(buf.get(..n).unwrap_or_default());
                    let mut lines = raw.lines();
                    let first = lines.next().unwrap_or_default();
                    let mut parts = first.split_whitespace();
                    let method = parts.next().unwrap_or_default().to_owned();
                    let path = parts.next().unwrap_or_default().to_owned();
                    let body = raw
                        .split_once("\r\n\r\n")
                        .map_or_else(String::new, |(_, b)| b.to_owned());

                    let (status, resp_body) = {
                        let mut guard = shared.lock().expect("state lock");
                        let is_graphql_read =
                            path.contains("/graphql") && body.contains("IssueComments");
                        guard.requests.push(RecordedRequest {
                            method: method.clone(),
                            path: path.clone(),
                            body: body.clone(),
                        });
                        if method == "GET" || is_graphql_read {
                            guard.read_error.clone().unwrap_or_else(|| {
                                (
                                    200,
                                    comments_response(&path, &body, &guard.comments).to_string(),
                                )
                            })
                        } else {
                            let code = guard.post_status;
                            if (200..=299).contains(&code) {
                                guard.comments.push(body);
                            }
                            let resp = if path.contains("/graphql") {
                                r#"{"data":{"commentCreate":{"success":true}}}"#.to_owned()
                            } else {
                                r#"{"id":"comment-1"}"#.to_owned()
                            };
                            (code, resp)
                        }
                    };
                    let response = format!(
                        "HTTP/1.1 {status} OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{resp_body}",
                        resp_body.len()
                    );
                    drop(stream.write_all(response.as_bytes()).await);
                });
            }
        });
        Self {
            base_url: format!("http://{addr}"),
            state,
            handle,
        }
    }

    fn seed_older_comments(&self) {
        self.state.lock().expect("state lock").comments = vec!["Older comment".to_owned(); 101];
    }

    fn set_post_status(&self, status: u16) {
        self.state.lock().expect("state lock").post_status = status;
    }

    fn post_count(&self) -> usize {
        self.state
            .lock()
            .expect("state lock")
            .requests
            .iter()
            .filter(|r| {
                r.method == "POST"
                    && !(r.path.contains("/graphql") && r.body.contains("IssueComments"))
            })
            .count()
    }

    fn comments(&self) -> Vec<String> {
        self.state.lock().expect("state lock").comments.clone()
    }
}

/// Serves one page of comments, oldest first, as each vendor's own API does.
fn comments_response(path: &str, body: &str, comments: &[String]) -> serde_json::Value {
    if path.starts_with("/graphql") {
        return linear_page(body, comments);
    }
    let url = reqwest::Url::parse(&format!("http://localhost{path}")).expect("mock request URL");
    let param = |name: &str| {
        url.query_pairs().find_map(|(key, value)| {
            (key == name).then(|| value.parse::<usize>().expect("numeric parameter"))
        })
    };
    let jira = path.starts_with("/ex/jira/");
    let size = param("maxResults")
        .or_else(|| param("per_page"))
        .or_else(|| param("limit"))
        .unwrap_or(30);
    let start = param("startAt")
        .or_else(|| param("from"))
        .unwrap_or_else(|| (param("page").unwrap_or(1) - 1) * size);
    let items: Vec<_> = comments
        .iter()
        .skip(start)
        .take(size)
        .map(|body| serde_json::json!({ "body": body, "content": body }))
        .collect();
    if path.starts_with("/api/v1/tickets/") {
        serde_json::json!({ "data": items })
    } else if jira {
        serde_json::json!({ "comments": items, "total": comments.len(), "startAt": start })
    } else {
        serde_json::json!(items)
    }
}

/// The page after the request's cursor, which here is a comment's number.
fn linear_page(body: &str, comments: &[String]) -> serde_json::Value {
    let request: serde_json::Value = serde_json::from_str(body).expect("a GraphQL request");
    let number = |name: &str| {
        let value = request.pointer(&format!("/variables/{name}"))?;
        value.as_u64().or_else(|| value.as_str()?.parse().ok())
    };
    let size = usize::try_from(number("first").expect("a page size")).expect("fits");
    let start = usize::try_from(number("after").unwrap_or(0)).expect("fits");
    let nodes: Vec<_> = comments
        .iter()
        .skip(start)
        .take(size)
        .map(|body| serde_json::json!({ "body": body }))
        .collect();
    let end = start + nodes.len();
    serde_json::json!({"data":{"issue":{"comments":{"nodes":nodes,
        "pageInfo":{"hasNextPage": end < comments.len(), "endCursor": end.to_string()}}}}})
}

impl Drop for MockVendor {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "loopback test HTTP client pointing at MockVendor"
)]
fn http_client() -> reqwest::Client {
    reqwest::Client::new()
}

/// Dimension 2.1: settled GitHub PR turn posts one comment via `GitHubPoster`,
/// embeds the hidden turn marker, and `redeliver()` skips double-posting.
#[tokio::test]
async fn test_integration_github_poster_delivers_and_dedupes_retry() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    fixture
        .seal_provider_grant(
            Provider::GitHub,
            r#"{"app":"github","access_token":"ghs-test-token"}"#.to_owned(),
        )
        .await;

    let vendor = MockVendor::start().await;
    vendor.seed_older_comments();
    let poster = GitHubPoster::new(fixture.grants(), http_client(), &vendor.base_url);
    let job = Outgoing {
        provider: Provider::GitHub.id().to_owned(),
        destination: r#"{"repository":"acme/web","number":42,"installation_id":77}"#.to_owned(),
        tenant_id: fixture.tenant().clone(),
        workspace_id: fixture.workspace().clone(),
        fleet_id: fixture.fleet().clone(),
        turn_id: fixture.event().clone(),
        answer: "PR #42 looks clean.".to_owned(),
    };

    assert_eq!(poster.deliver(&job).await, Verdict::Delivered);
    assert_eq!(vendor.post_count(), 1);
    let marker = format_turn_marker(&job.turn_id);
    assert!(
        vendor
            .comments()
            .last()
            .is_some_and(|c| c.contains("PR #42 looks clean.") && c.contains(&marker)),
        "comment must carry both answer and turn marker"
    );

    assert_eq!(poster.redeliver(&job).await, Verdict::Delivered);
    assert_eq!(
        vendor.post_count(),
        1,
        "redeliver() must detect existing turn marker and avoid double-posting"
    );

    fixture.cleanup().await;
}

async fn seed_symmetric_grants(fixture: &Fixture) {
    fixture
        .seal_provider_grant(
            Provider::Linear,
            r#"{"app":"linear","access_token":"lin-test-token"}"#.to_owned(),
        )
        .await;
    fixture
        .seal_provider_grant(
            Provider::Jira,
            r#"{"app":"jira","access_token":"jira-test-token","cloud_id":"cloud-1"}"#.to_owned(),
        )
        .await;
    fixture
        .seal_provider_grant(
            Provider::Zoho,
            r#"{"app":"zoho","access_token":"zoho-test-token","org_id":"org-9"}"#.to_owned(),
        )
        .await;
}

fn outgoing_job(
    fixture: &Fixture,
    provider: Provider,
    destination: &str,
    answer: &str,
) -> Outgoing {
    Outgoing {
        provider: provider.id().to_owned(),
        destination: destination.to_owned(),
        tenant_id: fixture.tenant().clone(),
        workspace_id: fixture.workspace().clone(),
        fleet_id: fixture.fleet().clone(),
        turn_id: fixture.event().clone(),
        answer: answer.to_owned(),
    }
}

/// Dimension 2.2: `LinearPoster`, `JiraPoster`, and `ZohoPoster` post comments
/// with markers, deduplicate retries, classify 429 vs 404/401, and emit
/// `app_outbound_delivered` via exhaustive `Posters` dispatch.
#[tokio::test]
async fn test_integration_symmetric_apps_receive_events_and_reply_in_origin_thread() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    seed_symmetric_grants(&fixture).await;

    let linear_mock = MockVendor::start().await;
    let jira_mock = MockVendor::start().await;
    let zoho_mock = MockVendor::start().await;
    for crowded in [&linear_mock, &jira_mock, &zoho_mock] {
        crowded.seed_older_comments();
    }
    let github_mock = MockVendor::start().await;

    let posters = Posters {
        slack: fixture.poster(&github_mock.base_url),
        github: GitHubPoster::new(fixture.grants(), http_client(), &github_mock.base_url),
        linear: LinearPoster::new(fixture.grants(), http_client(), &linear_mock.base_url),
        jira: JiraPoster::new(fixture.grants(), http_client(), &jira_mock.base_url),
        zoho: ZohoPoster::new(
            fixture.grants(),
            http_client(),
            Some(zoho_mock.base_url.clone()),
        ),
    };

    let linear_job = outgoing_job(
        &fixture,
        Provider::Linear,
        r#"{"issue_id":"iss-123"}"#,
        "Linear triage complete.",
    );
    let jira_job = outgoing_job(
        &fixture,
        Provider::Jira,
        r#"{"issue_key":"OPS-42"}"#,
        "Jira triage complete.",
    );
    let zoho_job = outgoing_job(
        &fixture,
        Provider::Zoho,
        r#"{"ticket_id":"tk-777"}"#,
        "Zoho triage complete.",
    );

    let capture = Capture::install();
    for job in [&linear_job, &jira_job, &zoho_job] {
        assert_eq!(
            dispatch(&posters, job, Attempt::First).await,
            Verdict::Delivered
        );
    }
    assert_eq!(
        (
            linear_mock.post_count(),
            jira_mock.post_count(),
            zoho_mock.post_count()
        ),
        (1, 1, 1)
    );

    let delivered_logs: Vec<_> = capture
        .events()
        .into_iter()
        .filter(|e| e.field("event") == Some("app_outbound_delivered"))
        .collect();
    assert_eq!(delivered_logs.len(), 3);
    for event in &delivered_logs {
        assert!(event.field("provider").is_some());
        assert!(event.field("workspace_id").is_some());
        assert!(event.field("attempt").is_some());
        assert!(event.field("duration_ms").is_some());
        assert!(event.field("answer").is_none(), "never log message body");
    }

    for job in [&linear_job, &jira_job, &zoho_job] {
        assert_eq!(
            dispatch(&posters, job, Attempt::Repeat).await,
            Verdict::Delivered
        );
    }
    assert_eq!(
        (
            linear_mock.post_count(),
            jira_mock.post_count(),
            zoho_mock.post_count()
        ),
        (1, 1, 1)
    );

    linear_mock.set_post_status(429);
    assert_eq!(
        dispatch(&posters, &linear_job, Attempt::First).await,
        Verdict::Retryable
    );
    jira_mock.set_post_status(404);
    assert_eq!(
        dispatch(&posters, &jira_job, Attempt::First).await,
        Verdict::Permanent
    );
    zoho_mock.set_post_status(401);
    assert_eq!(
        dispatch(&posters, &zoho_job, Attempt::First).await,
        Verdict::Permanent
    );

    fixture.cleanup().await;
}

#[tokio::test]
async fn invalid_destinations_and_disconnected_accounts_do_not_send_or_repeat_replies() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    let vendor = MockVendor::start().await;
    let origin = &vendor.base_url;
    let posters = Posters {
        slack: fixture.poster(origin),
        github: GitHubPoster::new(fixture.grants(), http_client(), origin),
        linear: LinearPoster::new(fixture.grants(), http_client(), origin),
        jira: JiraPoster::new(fixture.grants(), http_client(), origin),
        zoho: ZohoPoster::new(fixture.grants(), http_client(), Some(origin.clone())),
    };
    for (provider, empty, valid) in [
        (
            Provider::GitHub,
            r#"{"repository":"","number":0}"#,
            r#"{"repository":"team/docs","number":17}"#,
        ),
        (
            Provider::Linear,
            r#"{"issue_id":""}"#,
            r#"{"issue_id":"L-17"}"#,
        ),
        (
            Provider::Jira,
            r#"{"issue_key":""}"#,
            r#"{"issue_key":"OPS-17","cloud_id":"team"}"#,
        ),
        (
            Provider::Zoho,
            r#"{"ticket_id":""}"#,
            r#"{"ticket_id":"17","org_id":"team"}"#,
        ),
    ] {
        for destination in ["{}", empty, valid] {
            let job = outgoing_job(&fixture, provider, destination, "Finished the docs.");
            assert_eq!(
                dispatch(&posters, &job, Attempt::First).await,
                Verdict::Permanent
            );
            assert_eq!(
                dispatch(&posters, &job, Attempt::Repeat).await,
                Verdict::Permanent
            );
        }
    }
    assert!(
        vendor
            .state
            .lock()
            .expect("vendor requests")
            .requests
            .is_empty()
    );
    fixture.cleanup().await;
}

#[tokio::test]
async fn repeat_waits_for_a_verified_comment_history_before_posting() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    seed_symmetric_grants(&fixture).await;
    let linear_vendor = MockVendor::start().await;
    let zoho_vendor = MockVendor::start().await;
    let linear = LinearPoster::new(fixture.grants(), http_client(), &linear_vendor.base_url);
    let zoho = ZohoPoster::new(
        fixture.grants(),
        http_client(),
        Some(zoho_vendor.base_url.clone()),
    );
    let issue = outgoing_job(
        &fixture,
        Provider::Linear,
        r#"{"issue_id":"L-42"}"#,
        "Done.",
    );
    let ticket = outgoing_job(&fixture, Provider::Zoho, r#"{"ticket_id":"42"}"#, "Done.");
    for (status, body, expected) in [
        (503, "unavailable", Verdict::Retryable),
        (403, "permission denied", Verdict::Permanent),
        (200, "not JSON", Verdict::Retryable),
        (
            200,
            r#"{"errors":[{"message":"unavailable"}]}"#,
            Verdict::Retryable,
        ),
    ] {
        for vendor in [&linear_vendor, &zoho_vendor] {
            vendor.state.lock().expect("state").read_error = Some((status, body.to_owned()));
        }
        assert_eq!(linear.redeliver(&issue).await, expected);
        assert_eq!(zoho.redeliver(&ticket).await, expected);
    }
    assert_eq!(
        (linear_vendor.post_count(), zoho_vendor.post_count()),
        (0, 0)
    );
    linear_vendor.state.lock().expect("state").read_error = None;
    zoho_vendor.state.lock().expect("state").read_error = Some((204, String::new()));
    assert_eq!(linear.redeliver(&issue).await, Verdict::Delivered);
    assert_eq!(zoho.redeliver(&ticket).await, Verdict::Delivered);
    assert_eq!(
        (linear_vendor.post_count(), zoho_vendor.post_count()),
        (1, 1)
    );
    fixture.cleanup().await;
}
