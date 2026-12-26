//! An image a tool read rides the next turn inside the call's result, on the
//! wires that take one. A person's picture arrives with their own words.

use std::sync::Arc;
use std::time::Duration;

use af_egress::testing::RecordingTransport;
use af_wire::tool_trace::ToolCallStatus;
use afr_agent::Loop;
use afr_agent::ResultOutcome;
use afr_tools::Catalog;
use afr_tools::catalog::{BROWSER, BROWSER_OPEN, IMAGE, SCREENSHOT};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use guffbolt::tools::browser::{Action, Browser, BrowserFuture, Snapshot};
use serde_json::json;

use super::support::wires::Wire;
use super::support::{Fake, engine_hosting, payload, run_with, run_with_browser, run_with_uploads};
use super::{ANSWER, CALL_ID};

/// The screenshot the image suite's workspace holds, forty kibibytes of PNG.
const SHOT: &str = "shot.png";
const SHOT_BYTES: usize = 40 * 1024;
/// How long the suite waits on the guest agent before failing.
const PATIENCE: Duration = Duration::from_secs(20);

/// A real `format` image, 64 by 64, padded with zeros past its end marker to
/// `length` when that is longer: decoders stop at the marker.
pub(crate) fn real_image(format: image::ImageFormat, length: usize) -> Vec<u8> {
    let picture = image::RgbImage::from_pixel(64, 64, image::Rgb([200, 80, 40]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(picture)
        .write_to(&mut bytes, format)
        .unwrap();
    let mut bytes = bytes.into_inner();
    if format == image::ImageFormat::Png && length > bytes.len() {
        bytes.resize(length, 0);
    }
    bytes
}

/// A real guest agent served over a scratch workspace holding [`SHOT`].
async fn workspace_with_shot() -> (tempfile::TempDir, afr_guest_client::Client) {
    let scratch = tempfile::tempdir().unwrap();
    let socket = scratch.path().join("agent.sock");
    let root = scratch.path().join("workspace");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(
        root.join(SHOT),
        real_image(image::ImageFormat::Png, SHOT_BYTES),
    )
    .unwrap();
    tokio::spawn(async move { afg_agent::serve(&socket, &root).await });
    let client = afr_guest_client::Client::connect_within(
        &scratch.path().join("agent.sock"),
        PATIENCE,
        af_guest_wire::Sizes::DEFAULT,
    )
    .await
    .unwrap();
    (scratch, client)
}

/// The loop hosting the runner's whole catalog, driven by `fake`.
fn hosting(fake: &Fake) -> Loop {
    let (transport, _sent) = RecordingTransport::replying(200, "");
    engine_hosting(fake, Catalog::hosted(Arc::new(transport)))
}

#[tokio::test]
async fn test_image_attaches_to_next_turn() {
    let (_scratch, client) = workspace_with_shot().await;
    for wire in [Wire::Messages, Wire::Responses] {
        let mut fake = Fake::serve(vec![
            wire.call(CALL_ID, IMAGE.name(), &json!({"path": SHOT})),
            wire.answer(ANSWER),
        ])
        .await;
        let assigned = payload(&wire.provider(), &[IMAGE.name()], "look at the screenshot");

        let (output, _frames) = run_with(&hosting(&fake), &assigned, Some(&client)).await;

        assert!(
            matches!(output.result.outcome, ResultOutcome::Completed(_)),
            "{wire:?}: {:?}",
            output.result.outcome
        );
        let trace = output.trace.unwrap();
        assert_eq!(trace.calls[0].status, ToolCallStatus::Succeeded, "{wire:?}");
        let head = trace.calls[0].output_head.as_deref().unwrap_or_default();
        assert!(
            head.starts_with("Attached shot.png (40960 bytes, image/png)"),
            "{wire:?}: the thread reads the path and the size, never the bytes: {head:?}"
        );
        let seen = fake.seen();
        assert_eq!(seen.len(), 2, "{wire:?}");
        assert_eq!(
            wire.images(&seen[1].body),
            ["image/png"],
            "{wire:?}: the next request carries the image inside the call's result"
        );
        assert!(
            wire.images(&seen[0].body).is_empty(),
            "{wire:?}: the first request carried none"
        );
    }
}

#[derive(Debug)]
struct PageBrowser;

impl Browser for PageBrowser {
    fn open<'a>(&'a self, url: &'a str) -> BrowserFuture<'a, Snapshot> {
        Box::pin(async move { Ok(page_snapshot(url)) })
    }

    fn act(&self, _action: Action) -> BrowserFuture<'_, Snapshot> {
        Box::pin(async { Ok(page_snapshot("https://example.org/")) })
    }

    fn screenshot(&self) -> BrowserFuture<'_, bytes::Bytes> {
        Box::pin(async { Ok(real_image(image::ImageFormat::Png, 0).into()) })
    }
}

fn page_snapshot(url: &str) -> Snapshot {
    Snapshot {
        text: "Example Domains\nlink Documentation [e1]".into(),
        source: guffbolt::Source {
            url: url.into(),
            title: Some("Example Domains".into()),
        },
    }
}

#[tokio::test]
async fn no_offered_tool_refuses_every_call() {
    let (_scratch, client) = workspace_with_shot().await;
    let wire = Wire::Messages;
    let mut fake = Fake::serve(vec![
        wire.call(
            "open",
            BROWSER_OPEN.name(),
            &json!({"url":"https://example.org/"}),
        ),
        wire.call("read", BROWSER.name(), &json!({"action":"read"})),
        wire.call("capture", SCREENSHOT.name(), &json!({})),
        wire.answer(ANSWER),
    ])
    .await;
    let names = [BROWSER_OPEN.name(), BROWSER.name(), SCREENSHOT.name()];
    let assigned = payload(
        &wire.provider(),
        &names,
        "read the page and take a screenshot",
    );
    let (output, _frames) =
        run_with_browser(&hosting(&fake), &assigned, Some(&client), &PageBrowser).await;

    assert!(matches!(output.result.outcome, ResultOutcome::Completed(_)));
    let trace = output.trace.unwrap();
    let completed: Vec<_> = trace
        .calls
        .iter()
        .map(|call| (call.name.as_ref(), call.status))
        .collect();
    assert_eq!(
        completed,
        names.map(|name| (name, ToolCallStatus::Succeeded))
    );
    assert!(
        trace.calls[2]
            .output_head
            .as_deref()
            .unwrap_or_default()
            .starts_with("Attached a screenshot")
    );
    let seen = fake.seen();
    assert_eq!(wire.images(&seen[3].body), ["image/png"]);
}

/// The runner offers image tools on Chat Completions when `inputs` lists `image`,
/// and withholds them when `inputs` is `["text"]`.
#[tokio::test]
async fn a_text_only_model_is_not_offered_the_image_tool() {
    let wire = Wire::Chat;
    let mut fake = Fake::serve(vec![wire.answer(ANSWER)]).await;
    let assigned = payload(&wire.provider(), &[IMAGE.name()], "look at the screenshot");
    let (output, _frames) = run_with(&hosting(&fake), &assigned, None).await;
    assert!(matches!(output.result.outcome, ResultOutcome::Completed(_)));
    let seen = fake.seen();
    assert!(seen[0].body.to_string().contains("\"name\":\"image\""));

    let mut text_only_fake = Fake::serve(vec![wire.answer(ANSWER)]).await;
    let mut text_only = payload(&wire.provider(), &[IMAGE.name()], "look at the screenshot");
    text_only.policy.inference = Some(af_wire::inference::ModelInference {
        api: af_wire::inference::InferenceApi::Chat,
        base_url: format!("{}/v1", text_only_fake.base),
        dialect: None,
        max_output_tokens: 4096,
        max_input_tokens: None,
        inputs: vec![af_wire::inference::InputKind::Text],
    });
    let (transport, _sent) = RecordingTransport::replying(200, "");
    let engine = Loop::new(
        Catalog::hosted(Arc::new(transport)),
        af_providers::Connector::with_client(text_only_fake.client.clone()),
    );
    let (output, _frames) = run_with(&engine, &text_only, None).await;
    assert!(matches!(output.result.outcome, ResultOutcome::Completed(_)));
    let seen = text_only_fake.seen();
    assert!(!seen[0].body.to_string().contains("\"name\":\"image\""));
}

#[tokio::test]
async fn a_message_with_an_image_reaches_the_model() {
    let wire = Wire::Messages;
    let mut fake = Fake::serve(vec![wire.answer(ANSWER)]).await;
    let mut assigned = payload(&wire.provider(), &[], "What colour is the attached image?");
    let png = real_image(image::ImageFormat::Png, 0);
    let data = STANDARD.encode(&png);
    assigned.uploads.push(af_wire::run::RunUpload {
        id: "019a0000-0000-7000-8000-000000000077".to_owned(),
        name: Some("photo.png".to_owned()),
        media_type: "image/png".to_owned(),
        size_bytes: png.len() as u64,
        sha256: "ab".repeat(32),
        url: None,
    });
    let prepared = [afr_agent::PreparedUpload {
        id: "019a0000-0000-7000-8000-000000000077".to_owned(),
        placement: afr_agent::UploadPlacement::Placed,
        verified_bytes: Some(bytes::Bytes::from(png)),
    }];
    let (output, _frames) = run_with_uploads(&hosting(&fake), &assigned, &prepared).await;
    assert!(matches!(output.result.outcome, ResultOutcome::Completed(_)));
    let seen = fake.seen();
    let message = seen[0].body["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(message["role"], "user");
    let text = message["content"][0]["text"].as_str().unwrap();
    assert!(
        text.starts_with("What colour is the attached image?\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "/workspace/.agentsfleet/uploads/019a0000-0000-7000-8000-000000000077/photo.png"
        ),
        "{text}"
    );
    assert_eq!(message["content"][1]["type"], "image");
    assert_eq!(message["content"][1]["source"]["media_type"], "image/png");
    assert_eq!(message["content"][1]["source"]["data"], data);
}
