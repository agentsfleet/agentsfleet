use std::sync::Arc;

use af_egress::fixture::GRAFANA;
use af_egress::testing::{RecordingTransport, inbound, redirected};
use af_egress::{Outbound, Transport};
use serde_json::json;

use super::INITIAL;
use crate::catalog::HTTP_REQUEST;
use crate::runtime::ToolErrorCode;
use crate::testing::{RunFixture, call, sending};

#[tokio::test]
async fn should_retain_safe_context_when_redirects_stop() {
    for (case, reason, sends) in [
        (0, "valid bounded Location", 1),
        (1, "loop refused", 1),
        (
            2,
            "limit exceeded",
            usize::from(af_egress::redirect::MAX_REDIRECTS) + 1,
        ),
    ] {
        let run = RunFixture::new();
        let (transport, sent) = RecordingTransport::answering(move |request| {
            if case == 0 {
                return Ok(inbound(302, ""));
            }
            let target = if case == 1 {
                INITIAL.to_owned()
            } else {
                format!(
                    "https://{GRAFANA}{}/next?sig=private-signature",
                    request.url().path()
                )
            };
            Ok(redirected(302, request.url(), &target))
        });
        let tool = sending(&HTTP_REQUEST, Arc::new(transport));
        let output = call(&tool, &run.run(), json!({"url": INITIAL})).await;
        let code = if case == 0 {
            ToolErrorCode::InvalidArguments
        } else {
            ToolErrorCode::UpstreamUnreachable
        };
        assert_eq!(output.error_code, Some(code.into()));
        assert!(output.text.contains("Status: 302") && output.text.contains(reason));
        assert!(
            output.text.contains("Redirects followed:")
                && !output.text.contains("private-signature")
        );
        assert_eq!(sent.try_iter().count(), sends);
    }
}

#[derive(Debug)]
struct SlowHops;

#[async_trait::async_trait]
impl Transport for SlowHops {
    async fn send(&self, outbound: Outbound) -> af_egress::Result<af_egress::Inbound> {
        tokio::time::sleep(std::time::Duration::from_secs(20)).await;
        Ok(redirected(
            302,
            outbound.url(),
            &format!("{}/next", outbound.url().path()),
        ))
    }
}

#[tokio::test(start_paused = true)]
async fn should_share_one_deadline_across_redirect_hops() {
    let run = RunFixture::new();
    let tool = sending(&HTTP_REQUEST, Arc::new(SlowHops));
    let began = tokio::time::Instant::now();
    let output = call(&tool, &run.run(), json!({"url": INITIAL})).await;
    assert_eq!(
        output.error_code,
        Some(ToolErrorCode::UpstreamUnreachable.into())
    );
    assert!(output.text.contains("deadline exceeded"));
    assert_eq!(began.elapsed(), af_egress::REQUEST_TIMEOUT);
}
