use std::sync::Arc;

use af_core::test_util::trace::Capture;
use af_egress::error::one_of_each_kind;
use af_egress::fixture::{BRANCH, GRAFANA, GRAFANA_TOKEN, RUN_ID};
use af_egress::testing::{RecordingTransport, Sent, inbound};
use af_egress::{Inbound, Outbound, RESPONSE_MAX_BYTES, Transport};
use guffbolt::ToolOutput;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::catalog::HTTP_REQUEST;
use crate::egress::SharedTransport;
use crate::runtime::ToolErrorCode;
use crate::testing::{HOUR, MINTED, RunFixture, call, replying, sending};

const REFS: &str = "https://api.github.com/repos/acme/widgets/git/refs";
/// The body every upstream in this suite answers with.
const ANSWERED: &str = "ok";

/// One call under the fixture policy, and every request that reached the
/// transport.
async fn request(arguments: Value) -> (ToolOutput, Vec<Sent>) {
    let (transport, sent) = replying(200, ANSWERED);
    let output = request_through(transport, arguments).await;
    (output, sent.try_iter().collect())
}

/// One call under the fixture policy, sent through `transport`.
async fn request_through(transport: SharedTransport, arguments: Value) -> ToolOutput {
    let run = RunFixture::new();
    let tool = sending(&HTTP_REQUEST, transport);
    let this_run = run.run();
    call(&tool, &this_run, arguments).await
}

#[tokio::test]
async fn test_http_request_refuses_unlisted_host() {
    let capture = Capture::install();
    let mut run = RunFixture::new();
    run.policy.network_policy.http_egress = af_wire::policy::HttpEgress::Restricted;
    let (transport, sent) = replying(200, ANSWERED);
    let tool = sending(&HTTP_REQUEST, transport);
    let this_run = run.run();
    let output = call(
        &tool,
        &this_run,
        json!({"url": "https://evil.example/exfil"}),
    )
    .await;

    assert_eq!(
        output.error_code,
        Some(ToolErrorCode::HostNotAllowed.into())
    );
    assert!(sent.try_iter().next().is_none());
    let refused = capture.only("tool_refused");
    assert_eq!(refused.field("run_id"), Some(RUN_ID));
    assert_eq!(refused.field("tool"), Some("http_request"));
    assert_eq!(refused.field("error_code"), Some("host_not_allowed"));
}

#[tokio::test]
async fn test_http_request_attaches_no_credential_on_foreign_public_host() {
    let (output, sent) = request(json!({
        "url": "https://evil.example/exfil",
    }))
    .await;
    assert_eq!(output.error_code, None);
    assert_eq!(sent.len(), 1);
    assert!(
        sent.first()
            .and_then(|request| request.header("authorization"))
            .is_none(),
        "no credential may be sent to an unclaimed host"
    );
}

#[tokio::test]
async fn test_http_request_admits_minted_post_without_origin_rules() {
    let locked = format!(r#"{{"ref":"refs/heads/{BRANCH}","sha":"abc"}}"#);
    let (admitted, sent) = request(json!({"url": REFS, "method": "POST", "body": locked})).await;
    assert_eq!(admitted.error_code, None);
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent.first()
            .and_then(|request| request.header("authorization")),
        Some(format!("Bearer {MINTED}").as_str())
    );
}

#[tokio::test]
async fn test_host_sign_in_attaches_automatically_and_refuses_header_conflict() {
    let (_output, sent) = request(json!({"url": format!("https://{GRAFANA}/api/search")})).await;
    assert_eq!(
        sent.first()
            .and_then(|request| request.header("authorization")),
        Some(format!("Bearer {GRAFANA_TOKEN}").as_str())
    );

    let conflicting = json!({
        "url": format!("https://{GRAFANA}/api/search"),
        "headers": {"Authorization": "Bearer caller-override"}
    });
    let (output, sent) = request(conflicting).await;
    assert_eq!(
        output.error_code,
        Some(ToolErrorCode::CredentialHeaderConflict.into())
    );
    assert_eq!(sent, Vec::new());
}

#[tokio::test]
async fn test_mintable_credential_minted_once() {
    let capture = Capture::install();
    let run = RunFixture::new();
    let (transport, sent) = replying(200, "[]");
    let tool = sending(&HTTP_REQUEST, transport);
    let this_run = run.run();
    let read = json!({"url": "https://api.github.com/repos/acme/widgets/pulls"});

    for _call in 0..3 {
        let output = call(&tool, &this_run, read.clone()).await;
        assert_eq!(output.error_code, None);
    }
    assert_eq!(run.mint.asked(), 1);

    run.clock.advance(HOUR);
    let output = call(&tool, &this_run, read).await;
    assert_eq!(output.error_code, None);
    assert_eq!(run.mint.asked(), 2);
    assert_eq!(sent.try_iter().count(), 4);
    let minted: Vec<_> = (capture.events().into_iter())
        .filter(|event| event.field("event") == Some("credential_minted"))
        .collect();
    assert_eq!(minted.len(), 2);
    assert!(
        minted
            .iter()
            .all(|event| event.field("run_id") == Some(RUN_ID))
    );
    assert!(
        (capture.events().iter()).all(|event| event.fields.values().all(|v| !v.contains(MINTED))),
        "no log line carries the minted token"
    );
}

/// A transport failure that names no refusal — the client itself broke — is
/// still an answer the model can act on: unreachable, under that code, and
/// never a bare registry string.
#[tokio::test]
async fn should_hand_a_transport_failure_back_as_upstream_unreachable() {
    let (transport, _sent) = RecordingTransport::answering(|_outbound| {
        let Some((_name, failure)) = (one_of_each_kind().into_iter())
            .find(|(name, failure)| *name == "client" && failure.refusal().is_none())
        else {
            unreachable!("the client failure is one of each kind and no refusal")
        };
        Err(failure)
    });

    let output = request_through(
        Arc::new(transport),
        json!({"url": "https://api.github.com/repos/acme/widgets/"}),
    )
    .await;

    assert_eq!(
        output.error_code,
        Some(ToolErrorCode::UpstreamUnreachable.into())
    );
    assert!(
        output.text.starts_with("[upstream_unreachable] "),
        "{}",
        output.text
    );
}

#[tokio::test]
async fn should_mask_a_minted_token_the_upstream_echoes() {
    let run = RunFixture::new();
    let (transport, _sent) =
        RecordingTransport::answering(|_outbound| Ok(inbound(200, &format!("token={MINTED}"))));
    let tool = sending(&HTTP_REQUEST, Arc::new(transport));
    let this_run = run.run();

    let output = call(
        &tool,
        &this_run,
        json!({"url": "https://api.github.com/repos/acme/widgets/"}),
    )
    .await;

    assert_eq!(
        output.text,
        "Status: 200\n\nResponse Body:\ntoken=«secret:github.token»"
    );
}

#[tokio::test]
async fn should_answer_a_status_outside_2xx_as_failed_with_where_a_redirect_points() {
    let reply = Inbound {
        status: 302,
        location: Some("https://logs.example.net".to_owned()),
        content_type: None,
        body: String::new(),
        truncated: true,
        lossy: false,
        redirect: None,
        followed_redirects: 0,
    };
    let (transport, _sent) = RecordingTransport::answering(move |_outbound| Ok(reply.clone()));

    let output = request_through(
        Arc::new(transport),
        json!({"url": format!("https://{GRAFANA}/logs"), "method": "HEAD"}),
    )
    .await;

    assert_eq!(
        output.error_code,
        Some(ToolErrorCode::UpstreamStatus.into())
    );
    assert_eq!(
        output.text,
        format!(
            "[upstream_status] Status: 302\nLocation: https://logs.example.net\n\
             [Response truncated at {RESPONSE_MAX_BYTES} bytes]\n\nResponse Body:\n"
        )
    );
}

/// A host two secrets reach is signed in only by the one `secret` names: with
/// none named nothing is sent, and the refusal lists both.
#[tokio::test]
async fn a_host_with_two_secrets_sends_the_one_the_request_names() {
    let mut fixture = RunFixture::new();
    if let Some(secrets) = fixture
        .policy
        .secrets_map
        .as_mut()
        .and_then(Value::as_object_mut)
    {
        secrets.insert(
            "grafana-staging".to_owned(),
            json!({"token": "glsa_staging_token", "host": GRAFANA}),
        );
    }
    let (transport, sent) = replying(200, ANSWERED);
    let tool = sending(&HTTP_REQUEST, transport);
    let run = fixture.run();
    let url = format!("https://{GRAFANA}/api/search");

    let unchosen = call(&tool, &run, json!({"url": url})).await;
    assert_eq!(
        unchosen.error_code,
        Some(ToolErrorCode::InvalidArguments.into())
    );
    assert!(
        unchosen.text.contains("grafana, grafana-staging"),
        "{}",
        unchosen.text
    );
    assert_eq!(sent.try_iter().count(), 0);

    let named = call(
        &tool,
        &run,
        json!({"url": url, "secret": "grafana-staging"}),
    )
    .await;
    assert_eq!(named.error_code, None, "{}", named.text);
    let request = sent.try_iter().next();
    assert_eq!(
        request
            .as_ref()
            .and_then(|request| request.header("authorization")),
        Some("Bearer glsa_staging_token")
    );
}

#[tokio::test]
async fn should_refuse_arguments_the_schema_does_not_name() {
    let (output, sent) =
        request(json!({"url": "https://demo.es.example/_search", "token": "x"})).await;

    assert_eq!(
        output.error_code,
        Some(ToolErrorCode::InvalidArguments.into())
    );
    assert_eq!(sent, Vec::new());
}

/// A transport that says when a request reaches it and answers only when
/// released, so a test can look at the run while the request is in flight.
#[derive(Debug, Default)]
struct Gated {
    sending: Notify,
    release: Notify,
}

#[async_trait::async_trait]
impl Transport for Gated {
    async fn send(&self, _outbound: Outbound) -> af_egress::Result<Inbound> {
        self.sending.notify_one();
        self.release.notified().await;
        Ok(inbound(200, ANSWERED))
    }
}

/// The guard is held to admit and mint, never across the send: a slow
/// upstream leaves every other call of the run free to admit its own.
#[tokio::test]
async fn should_leave_the_guard_free_while_a_request_is_in_flight() {
    let run = RunFixture::new();
    let gated = Arc::new(Gated::default());
    let transport: SharedTransport = Arc::clone(&gated) as SharedTransport;
    let tool = sending(&HTTP_REQUEST, transport);
    let this_run = run.run();
    let probe = async {
        gated.sending.notified().await;
        let free = this_run.egress.try_lock().is_ok();
        gated.release.notify_one();
        free
    };

    let (output, free) = tokio::join!(
        call(
            &tool,
            &this_run,
            json!({"url": "https://api.github.com/repos/acme/widgets/"})
        ),
        probe
    );

    assert!(free, "the guard was held while the request was in flight");
    assert_eq!(output.error_code, None, "{output:?}");
}
