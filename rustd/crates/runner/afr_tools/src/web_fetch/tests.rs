use std::sync::Arc;

use af_egress::testing::{RecordingTransport, Sent, inbound};
use async_trait::async_trait;
use guffbolt::ToolOutput;
use serde_json::{Value, json};

use crate::catalog::{HTTP_REQUEST, WEB_FETCH};
use crate::egress::SharedTransport;
use crate::runtime::ToolErrorCode;
use crate::testing::{MINTED, RunFixture, call, replying, sending};
use crate::verbs::{RunVerbs, ScheduleCall, Unanswered, WebUnanswered};

const PAGE: &str = "https://demo.es.example/docs";

#[derive(Debug)]
struct LocalReadVerbs;

#[async_trait]
impl RunVerbs for LocalReadVerbs {
    async fn schedules(&self, _: ScheduleCall<'_>) -> Result<String, Unanswered> {
        Err(Unanswered::Unreachable)
    }

    async fn message(&self, _: u64, _: &str) -> Result<bool, Unanswered> {
        Err(Unanswered::Unreachable)
    }

    async fn web_extract(
        &self,
        _call_number: u64,
        _url: &str,
    ) -> Result<af_wire::web::ExtractResponse, WebUnanswered> {
        Err(WebUnanswered::LocalReadPermitted)
    }
}

async fn fetch(transport: SharedTransport, arguments: Value) -> ToolOutput {
    let run = RunFixture::new();
    let tool = sending(&WEB_FETCH, transport);
    let run = run.run_reaching(&LocalReadVerbs);
    call(&tool, &run, arguments).await
}

async fn fetched(arguments: Value) -> (ToolOutput, Vec<Sent>) {
    let (transport, sent) = replying(200, "plain text");
    let output = fetch(transport, arguments).await;
    (output, sent.try_iter().collect())
}

#[tokio::test]
async fn test_web_fetch_is_get_only_and_credential_free() {
    for refused in [
        json!({"url": PAGE, "method": "POST"}),
        json!({"url": PAGE, "headers": {"Authorization": "${secrets.grafana.token}"}}),
    ] {
        let (output, sent) = fetched(refused).await;
        assert_eq!(
            output.error_code,
            Some(ToolErrorCode::InvalidArguments.into())
        );
        assert_eq!(sent, Vec::new());
    }

    let (output, sent) = fetched(json!({"url": "https://${secrets.grafana.host}/"})).await;
    assert_eq!(
        output.error_code,
        Some(ToolErrorCode::CredentialPlacementNotAllowed.into())
    );
    assert_eq!(sent, Vec::new());

    let (output, sent) = fetched(json!({"url": PAGE})).await;
    assert_eq!(output.text, "plain text");
    assert_eq!(sent.len(), 1);
    assert!(sent.iter().all(|request| request.method == "GET"
        && request.headers.is_empty()
        && request.body.is_none()));
}

#[tokio::test]
async fn should_read_a_page_as_its_text() {
    let (transport, _sent) = RecordingTransport::answering(|_outbound| {
        let mut page = inbound(
            200,
            "<html><head><script>steal()</script><style>p{}</style></head>\
             <body><h1>Runbook</h1><p>Restart the worker.</p></body></html>",
        );
        page.content_type = Some("text/html; charset=utf-8".to_owned());
        Ok(page)
    });

    let output = fetch(Arc::new(transport), json!({"url": PAGE, "max_chars": 500})).await;

    assert!(output.text.contains("Runbook"), "{}", output.text);
    assert!(
        output.text.contains("Restart the worker."),
        "{}",
        output.text
    );
    assert!(!output.text.contains('<'), "{}", output.text);
    assert!(!output.text.contains("steal()"), "{}", output.text);
}

#[tokio::test]
async fn should_mask_a_minted_token_a_page_spells_in_entities() {
    let run = RunFixture::new();
    let run = run.run_reaching(&LocalReadVerbs);
    let (minting, _sent) = replying(200, "ok");
    let request = sending(&HTTP_REQUEST, minting);
    let read = json!({
        "url": "https://api.github.com/repos/acme/widgets/",
        "headers": {"Authorization": "Bearer ${secrets.github.token}"},
    });
    assert_eq!(call(&request, &run, read).await.error_code, None);
    let (page, _sent) = RecordingTransport::answering(|_outbound| {
        let mut page = inbound(200, &format!("<p>&#103;{}</p>", &MINTED[1..]));
        page.content_type = Some("text/html".to_owned());
        Ok(page)
    });
    let fetch = sending(&WEB_FETCH, Arc::new(page));

    let output = call(&fetch, &run, json!({"url": PAGE})).await;

    assert!(
        output.text.contains("«secret:github.token»"),
        "{}",
        output.text
    );
    assert!(!output.text.contains(MINTED), "{}", output.text);
}
