//! Operating thresholds compact tool data using the physical model headroom.

use std::sync::Arc;
use std::time::Duration;

use af_egress::testing::RecordingTransport;
use afr_agent::ResultOutcome;
use afr_tools::{
    Catalog,
    catalog::{FILE_READ, IMAGE},
};
use serde_json::json;

use super::support::{
    Fake, Reply, engine_hosting, payload, run_with,
    wires::{self, Wire},
};

const OPERATING: u32 = 8192;
/// Lines in the tool result. Each is 21 bytes on the wire (its newline
/// escaped), so about 10.5 estimated tokens: one read (7,980) passes the
/// operating cap's 90 percent (7,373) and two reads (15,960) pass the larger
/// cap's (14,400), while one read and the screenshot's encoded bytes stay
/// under it.
const LINES: usize = 760;
/// What the runtime estimates a sent body at.
fn estimated(raw: &[u8]) -> u64 {
    guffbolt_ai::wire::input_tokens(std::str::from_utf8(raw).unwrap()) as u64
}
const PHYSICAL: u32 = 32_768;
const FILE: &str = "context.txt";
const SHOT: &str = "shot.png";
const FRESH_SIGNATURE: &str = "fresh-prefix-signature";
const OLD_SIGNATURE: &str = "old-prefix-signature";

fn configured_run(fake: &Fake, tools: &[&str], message: &str) -> af_wire::run::RunPayload<'static> {
    let mut held = payload(&Wire::Messages.provider(), tools, message);
    held.policy.inference = Some(af_wire::inference::ModelInference {
        api: af_wire::inference::InferenceApi::Messages,
        base_url: format!("{}/v1", fake.base),
        dialect: None,
        max_output_tokens: 4096,
        inputs: af_wire::inference::default_inputs(),
    });
    held.policy.model_context_tokens = PHYSICAL;
    held.policy.context.context_cap_tokens = OPERATING;
    held
}

async fn workspace() -> (tempfile::TempDir, afr_guest_client::Client, String) {
    let scratch = tempfile::tempdir().unwrap();
    let socket = scratch.path().join("agent.sock");
    let root = scratch.path().join("workspace");
    std::fs::create_dir(&root).unwrap();
    let text = "bounded tool result\n".repeat(LINES);
    std::fs::write(root.join(FILE), &text).unwrap();
    std::fs::write(
        root.join(SHOT),
        super::images::real_image(image::ImageFormat::Png, 0),
    )
    .unwrap();
    tokio::spawn(async move { afg_agent::serve(&socket, &root).await });
    let client = afr_guest_client::Client::connect_within(
        &scratch.path().join("agent.sock"),
        Duration::from_secs(20),
        af_guest_wire::Sizes::DEFAULT,
    )
    .await
    .unwrap();
    (scratch, client, text)
}

fn tool_reply(wire: Wire) -> Reply {
    let Reply::Stream(mut events) =
        wire.call("read-context", FILE_READ.name(), &json!({"path": FILE}))
    else {
        panic!("the tool reply streams");
    };
    let start = events
        .iter_mut()
        .find(|event| event.contains("event: message_start"))
        .unwrap();
    assert!(start.contains("\"input_tokens\":6"));
    *start = start.replace("\"input_tokens\":6", "\"input_tokens\":8192");
    Reply::Stream(events)
}

// Value: protects=compaction preserves tools after crossing the operating threshold;
// fails_when=physical headroom is incorrectly clamped to the fleet operating cap;
// why_new=existing provider bounds do not drive a tools-disabled summary and continuation;
// seam=local HTTPS provider and real guest agent socket;
// no_claim=live provider or sandbox acceptance.
#[tokio::test]
async fn a_tool_result_past_the_operating_cap_is_compacted_before_tools_continue() {
    let (_scratch, client, _text) = workspace().await;
    let wire = Wire::Messages;
    let notes = json!({"goal":"Read context.txt, then answer.","constraints":[],"decisions":[],
        "completed":["Read context.txt"],"remaining":["answer"],"references":["context.txt"]})
    .to_string();
    let mut fake = Fake::serve(vec![
        tool_reply(wire),
        wire.answer(&notes),
        wire.answer("Final answer"),
    ])
    .await;
    let held = configured_run(&fake, &[FILE_READ.name()], "Read context.txt, then answer.");
    let (transport, _sent) = RecordingTransport::replying(200, "");
    let engine = engine_hosting(&fake, Catalog::hosted(Arc::new(transport)));

    let (output, _frames) = run_with(&engine, &held, Some(&client)).await;

    assert!(
        matches!(output.result.outcome, ResultOutcome::Completed(_)),
        "{:?}",
        output.result.outcome
    );
    assert_eq!(output.result.content, "Final answer");
    assert_requests(&mut fake, wire);
}

fn assert_requests(fake: &mut Fake, wire: Wire) {
    let seen = fake.seen();
    assert_eq!(
        seen.len(),
        3,
        "tool turn, silent summary, then normal continuation"
    );
    assert_eq!(wire.offered(&seen[0].body), [FILE_READ.name()]);
    assert!(
        wire.offered(&seen[1].body).is_empty(),
        "summary has no tools"
    );
    assert_eq!(
        seen[1].body["max_tokens"], 4096,
        "the summary writes the model's whole output allowance the window holds"
    );
    assert!(seen[1].body.to_string().contains("bounded tool result"));
    assert_eq!(wire.offered(&seen[2].body), [FILE_READ.name()]);
    assert!(
        seen[2]
            .body
            .to_string()
            .contains("Read context.txt, then answer.")
    );
    assert!(!seen[2].body.to_string().contains("bounded tool result"));
    assert!(estimated(&seen[1].raw) > u64::from(OPERATING));
    for request in &seen {
        let output_cap = request.body["max_tokens"].as_u64().unwrap();
        assert!(output_cap > 0 && output_cap <= 4096);
        assert!(output_cap + estimated(&request.raw) <= u64::from(PHYSICAL));
    }
}

#[tokio::test]
async fn fresh_images_and_signed_tool_turns_survive_after_compaction() {
    let (_scratch, client, _text) = workspace().await;
    let wire = Wire::Messages;
    let notes = json!({"goal":"Inspect the screenshot after context.txt.","constraints":[],
        "decisions":[],"completed":["Read context.txt"],"remaining":["inspect screenshot"],
        "references":[FILE, SHOT]})
    .to_string();
    let mut fake = Fake::serve(vec![
        tool_reply(wire),
        wire.answer(&notes),
        wires::thinking_call(
            "inspect the pixels",
            FRESH_SIGNATURE,
            "read-shot",
            IMAGE.name(),
            &json!({"path": SHOT}),
        ),
        wire.answer("Screenshot inspected"),
    ])
    .await;
    let held = configured_run(
        &fake,
        &[FILE_READ.name(), IMAGE.name()],
        "Read context.txt, then inspect shot.png.",
    );
    let (transport, _sent) = RecordingTransport::replying(200, "");
    let engine = engine_hosting(&fake, Catalog::hosted(Arc::new(transport)));

    let (output, _frames) = run_with(&engine, &held, Some(&client)).await;

    assert_eq!(
        output.result.content, "Screenshot inspected",
        "{:?}",
        output.result.outcome
    );
    let seen = fake.seen();
    assert_eq!(seen.len(), 4, "one summary and three normal tool turns");
    assert_eq!(wire.offered(&seen[1].body), [] as [String; 0]);
    assert_eq!(wire.images(&seen[3].body), ["image/png"]);
    assert_fresh_signed_image_turn(&seen[3].body);
}

fn assert_fresh_signed_image_turn(body: &serde_json::Value) {
    let messages = body["messages"].as_array().unwrap();
    let assistant = messages
        .iter()
        .rev()
        .find(|message| message["role"] == "assistant")
        .unwrap();
    assert_eq!(assistant["content"][0]["type"], "thinking");
    assert_eq!(assistant["content"][0]["signature"], FRESH_SIGNATURE);
    assert_eq!(assistant["content"][1]["type"], "tool_use");
    assert_eq!(assistant["content"][1]["id"], "read-shot");
    let result = messages.last().unwrap();
    assert_eq!(result["content"][0]["type"], "tool_result");
    assert_eq!(result["content"][0]["tool_use_id"], "read-shot");
    let shot = super::images::real_image(image::ImageFormat::Png, 0);
    assert_eq!(
        result["content"][0]["content"][1]["source"]["data"],
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, shot)
    );
}

#[tokio::test]
async fn compaction_clears_old_signed_replay_but_keeps_the_retained_tool_exchange() {
    let (_scratch, client, _text) = workspace().await;
    let wire = Wire::Messages;
    let notes = json!({"goal":"Inspect shot.png after reading context.txt twice.",
        "constraints":[],"decisions":[],"completed":["Read context.txt"],
        "remaining":["inspect screenshot"],"references":[FILE, SHOT]})
    .to_string();
    let context = json!({"path": FILE});
    let shot = json!({"path": SHOT});
    let call = wires::thinking_call;
    let read = FILE_READ.name();
    let image = IMAGE.name();
    let mut fake = Fake::serve(vec![
        tool_reply(wire),
        call("read again", OLD_SIGNATURE, "old-read", read, &context),
        wire.answer(&notes),
        call("inspect pixels", FRESH_SIGNATURE, "read-shot", image, &shot),
        wire.answer("Screenshot inspected"),
    ])
    .await;
    let prompt = "Read context.txt twice, then inspect shot.png.";
    let mut held = configured_run(&fake, &[read, image], prompt);
    held.policy.context.context_cap_tokens = 16_000;
    let (transport, _sent) = RecordingTransport::replying(200, "");
    let engine = engine_hosting(&fake, Catalog::hosted(Arc::new(transport)));

    let (output, _frames) = run_with(&engine, &held, Some(&client)).await;

    assert_eq!(output.result.content, "Screenshot inspected");
    let seen = fake.seen();
    assert_eq!(seen.len(), 5);
    assert_eq!(wire.offered(&seen[2].body), [] as [String; 0]);
    let tools = wire.offered(&seen[3].body);
    assert!(tools.contains(&IMAGE.name().to_owned()));
    assert!(!seen[3].body.to_string().contains(OLD_SIGNATURE));
    let messages = seen[3].body["messages"].as_array().unwrap();
    assert!(messages.iter().any(|message| message["role"] == "assistant"
        && message["content"][0]["type"] == "tool_use"
        && message["content"][0]["id"] == "old-read"));
    let results = wire.results(&seen[3].body);
    assert!(
        results
            .iter()
            .any(|text| text.contains("bounded tool result"))
    );
    assert_fresh_signed_image_turn(&seen[4].body);
}
