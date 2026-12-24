//! What the endpoint adds around the library, on a private router of the
//! test's own.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::convert::Infallible;
use std::time::Duration;

use af_core::test_util::trace::{Capture, CapturedEvent};
use axum::Router;
use axum::body::Bytes;
use axum::response::IntoResponse as _;
use axum::routing::{MethodRouter, get};
use http::header::{ACCEPT, HOST};
use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::*;

const HOSTED: &str = "mcp.fixture.test";

/// One call of `list_tenant_workspaces`, whose route `answer` stands in for.
async fn listed(answer: MethodRouter) -> Response {
    let router = Router::new().route("/v1/tenants/me/workspaces", answer);
    let tools = Tools::new(Catalogue::embedded(), router, "https://app.fixture.test");
    let message = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "list_tenant_workspaces", "arguments": {} },
    });
    let request = Request::post("/mcp")
        .header(HOST, HOSTED)
        .header(CONTENT_TYPE, "application/json")
        .header(ACCEPT, "application/json, text/event-stream")
        .body(Body::from(message.to_string()))
        .expect("a request");
    call(Extension(Server::over(HOSTED, tools)), request)
        .await
        .into_response()
}

async fn json_of(response: Response) -> Value {
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("a body in memory");
    serde_json::from_slice(&body).expect("a JSON body")
}

#[test]
fn the_token_stops_at_the_guard() {
    let mut request = Request::new(Body::empty());
    request.extensions_mut().insert("the proven person");
    request
        .headers_mut()
        .insert(AUTHORIZATION, HeaderValue::from_static("Bearer fixture"));

    let handed = without_token(request);

    assert_eq!(
        handed.extensions().get::<&str>(),
        Some(&"the proven person")
    );
    assert!(handed.headers().is_empty());
}

/// As a route stops: dropping the call drops the work, not only the wait.
#[tokio::test]
async fn a_tool_stops_when_its_app_hangs_up() {
    let (held, dropped) = oneshot::channel::<Infallible>();
    let (begun, started) = oneshot::channel();
    let work = std::sync::Mutex::new(Some((held, begun)));
    let work = Arc::new(work);
    let route = get(async move || {
        let taken = work.lock().expect("the lock").take();
        let (_held, begun) = taken.expect("one call");
        begun.send(()).expect("the test waits");
        std::future::pending::<()>().await;
    });

    let hung_up = tokio::spawn(listed(route));
    started.await.expect("the tool starts");
    hung_up.abort();

    let stopped = tokio::time::timeout(Duration::from_secs(5), dropped).await;
    assert!(stopped.expect("the tool stops").is_err());
}

/// Neither is the app's to put right. It is told no more than that, and an
/// operator finds the cause in one line.
#[tokio::test]
async fn an_answer_that_cannot_be_read_is_our_fault() {
    let broken = || {
        let failed = futures_util::stream::iter([Err::<Bytes, _>(std::io::Error::other("cut"))]);
        Body::from_stream(failed)
    };
    let capture = Capture::install();
    for (route, cause) in [
        (get(async || vec![0xff_u8]), "invalid utf-8"),
        (get(async move || broken()), "cut"),
    ] {
        let answered = json_of(listed(route).await).await;
        assert_eq!(
            answered.pointer("/error"),
            Some(&json!({ "code": -32603, "message": "The answer could not be read" })),
            "{answered}"
        );
        let ours =
            |event: &CapturedEvent| event.field("event") == Some("mcp_tool_answer_unreadable");
        let event = capture.events().into_iter().rfind(ours).expect("a line");
        assert_eq!(event.field("error_code"), Some("UZ-INTERNAL-003"));
        let reason = event.field("reason").expect("a cause");
        assert!(reason.contains(cause), "{reason}");
    }
}

#[tokio::test]
async fn a_plain_refusal_gets_a_code_and_the_protocols_own_passes() {
    let capture = Capture::install();
    let plain = |status: StatusCode| (status, "in the library's words").into_response();
    for (status, expected) in [
        (StatusCode::FORBIDDEN, "UZ-AUTH-001"),
        (StatusCode::BAD_REQUEST, "UZ-REQ-001"),
        (StatusCode::NOT_ACCEPTABLE, "UZ-REQ-001"),
        (StatusCode::UNSUPPORTED_MEDIA_TYPE, "UZ-REQ-001"),
        (StatusCode::INTERNAL_SERVER_ERROR, "UZ-INTERNAL-003"),
    ] {
        let problem = json_of(coded(plain(status))).await;
        assert_eq!(
            problem.get("error_code"),
            Some(&json!(expected)),
            "{status}"
        );
    }
    let failed = |event: &CapturedEvent| event.field("event") == Some("mcp_library_failed");
    assert_eq!(capture.events().into_iter().filter(failed).count(), 1);

    let protocol = (
        StatusCode::NOT_FOUND,
        axum::Json(json!({ "jsonrpc": "2.0" })),
    );
    let passed = coded(protocol.into_response());
    assert_eq!(passed.status(), StatusCode::NOT_FOUND);
    assert_eq!(json_of(passed).await, json!({ "jsonrpc": "2.0" }));
}
