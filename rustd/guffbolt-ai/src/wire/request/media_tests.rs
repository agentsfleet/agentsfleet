//! Media encoding across all five wires, not-sent downgrades, Chat tool-image
//! promotion, and non-image tool media downgrades.

#![expect(
    clippy::unwrap_used,
    reason = "test module: fixture preconditions must fail loudly"
)]

use bytes::Bytes;
use serde_json::{Value, json};

use super::tests::{CALL_ID, OUTPUT, route_for};
use super::{Wire, canonical, context_document, request};
use crate::{Call, Inputs, Kind, Media, MediaType, Message, Part, Replay, Request, ToolSpec};

const MODEL: &str = "model-next";

fn encode_wire(wire: Wire, dialect: Option<&str>, inputs: Inputs, messages: &[Message]) -> Value {
    encode_wire_with_tools(wire, dialect, inputs, messages, &[])
}

fn encode_wire_with_tools(
    wire: Wire,
    dialect: Option<&str>,
    inputs: Inputs,
    messages: &[Message],
    tools: &[ToolSpec<'_>],
) -> Value {
    let route = route_for(wire, dialect);
    let turn = Request {
        model: MODEL,
        instructions: "Read the attachment.",
        messages,
        tools,
        cache_key: "",
        max_output_tokens: None,
        reasoning_effort: None,
        single_attempt: false,
    };
    let built = request(&route, inputs, &turn).unwrap();
    let encoded = route.encode_stream(MODEL, built).unwrap();
    let body = crate::wire::json::json_request(encoded.request)
        .unwrap()
        .into_body();
    serde_json::from_slice(&body).unwrap()
}

fn sample(media_type: MediaType, name: Option<&str>) -> Media {
    let base = Media::new(media_type, Bytes::from_static(b"fixture-bytes"));
    match name {
        Some(name) => base.with_name(name),
        None => base,
    }
}

fn tool_conversation(result_parts: Vec<Part>) -> Vec<Message> {
    vec![
        Message::user("inspect the file"),
        Message::Assistant {
            text: String::new(),
            calls: vec![Call {
                id: CALL_ID.to_owned(),
                name: "image".to_owned(),
                arguments: json!({"path": "shot.png"}),
            }],
            replay: Replay::default(),
        },
        Message::ToolResult {
            call_id: CALL_ID.to_owned(),
            parts: result_parts,
        },
    ]
}

fn assert_wire_carries(wire: Wire, dialect: Option<&str>, pairs: &[(MediaType, &str)]) {
    for &(media_type, marker) in pairs {
        let messages = [Message::user_parts(vec![
            Part::text("read"),
            Part::media(sample(media_type, Some("clip"))),
        ])];
        let body = encode_wire(wire, dialect, Inputs::ALL, &messages).to_string();
        assert!(body.contains(marker), "{wire:?} {media_type:?}: {body}");
    }
}

fn assert_lacks(wire: Wire, dialect: Option<&str>, missing: &[Kind]) {
    let inputs = route_for(wire, dialect).inputs(MODEL);
    for &kind in missing {
        assert!(!inputs.contains(kind), "{wire:?} {dialect:?} {kind:?}");
    }
}

const CHAT_MEDIA_CASES: &[(MediaType, &str)] = &[
    (MediaType::Png, "\"image_url\""),
    (MediaType::Jpeg, "\"image_url\""),
    (MediaType::Gif, "\"image_url\""),
    (MediaType::Webp, "\"image_url\""),
    (MediaType::Pdf, "\"file\""),
    (MediaType::Wav, "\"input_audio\""),
    (MediaType::Mp3, "\"input_audio\""),
    (MediaType::Aiff, "\"input_audio\""),
    (MediaType::Aac, "\"input_audio\""),
    (MediaType::Ogg, "\"input_audio\""),
    (MediaType::Flac, "\"input_audio\""),
    (MediaType::Mp4Audio, "\"input_audio\""),
    (MediaType::Mp4, "\"video_url\""),
    (MediaType::Mpeg, "\"video_url\""),
    (MediaType::QuickTime, "\"video_url\""),
    (MediaType::Webm, "\"video_url\""),
    (MediaType::Avi, "\"video_url\""),
];

const GEMINI_MEDIA_CASES: &[(MediaType, &str)] = &[
    (MediaType::Png, "\"inlineData\""),
    (MediaType::Pdf, "\"inlineData\""),
    (MediaType::Wav, "\"inlineData\""),
    (MediaType::Mp4, "\"inlineData\""),
];

// Each wire sends each kind its provider carries; image/gif on Gemini becomes
// the not-sent line; unsupported cells are excluded from inputs().
#[test]
fn each_wire_sends_each_kind_the_table_carries() {
    assert_wire_carries(Wire::Chat, None, CHAT_MEDIA_CASES);
    assert_lacks(Wire::Chat, Some("deepseek"), &[Kind::Image]);
    assert_lacks(Wire::Chat, Some("openai"), &[Kind::Video]);
    assert_wire_carries(
        Wire::Responses,
        None,
        &[
            (MediaType::Png, "\"input_image\""),
            (MediaType::Pdf, "\"input_file\""),
        ],
    );
    assert_lacks(Wire::Responses, None, &[Kind::Audio, Kind::Video]);
    assert_wire_carries(
        Wire::Messages,
        None,
        &[
            (MediaType::Png, "\"type\":\"image\""),
            (MediaType::Pdf, "\"type\":\"document\""),
        ],
    );
    assert_lacks(Wire::Messages, None, &[Kind::Audio, Kind::Video]);
    assert_wire_carries(Wire::Gemini, None, GEMINI_MEDIA_CASES);
    let gif_msg = [Message::user_parts(vec![Part::media(sample(
        MediaType::Gif,
        Some("anim.gif"),
    ))])];
    let gif_body = encode_wire(Wire::Gemini, None, Inputs::ALL, &gif_msg).to_string();
    assert!(!gif_body.contains("\"inlineData\""), "{gif_body}");
    assert!(
        gif_body.contains("[image \\\"anim.gif\\\" not sent: this request cannot carry image]")
    );
    assert_wire_carries(Wire::Ollama, None, &[(MediaType::Png, "\"images\"")]);
    assert_lacks(Wire::Ollama, None, &[Kind::Pdf, Kind::Audio, Kind::Video]);
    let png_msg = [Message::user_parts(vec![Part::media(sample(
        MediaType::Png,
        None,
    ))])];
    let text_only = encode_wire(Wire::Chat, None, Inputs::TEXT, &png_msg).to_string();
    assert!(!text_only.contains("\"image_url\""), "{text_only}");
    assert!(text_only.contains("[image not sent: this request cannot carry image]"));
}

// An unlisted part becomes the not-sent line, leaving the original message unchanged.
#[test]
fn a_part_the_model_does_not_list_becomes_one_line_of_text() {
    let pdf = sample(MediaType::Pdf, Some("q3.pdf"));
    let messages = vec![Message::user_parts(vec![
        Part::text("summarize"),
        Part::media(pdf),
    ])];
    let before = messages.clone();

    let body = encode_wire(Wire::Messages, None, Inputs::TEXT_AND_IMAGE, &messages).to_string();

    assert!(!body.contains("\"document\""), "{body}");
    assert!(
        body.contains("[pdf \\\"q3.pdf\\\" not sent: this request cannot carry pdf]"),
        "{body}"
    );
    assert_eq!(messages, before, "the caller's message must stay intact");
}

// On Chat Completions a tool's picture moves out of the tool message into a
// following user message.
#[test]
fn chat_moves_a_tools_picture_to_the_next_user_message() {
    let schema = json!({"type": "object", "properties": {"path": {"type": "string"}}});
    let tools = [ToolSpec {
        name: "image",
        description: "Inspect an image file",
        parameters: &schema,
    }];
    let messages = tool_conversation(vec![
        Part::text(OUTPUT),
        Part::media(sample(MediaType::Png, Some("shot.png"))),
    ]);

    let body = encode_wire_with_tools(Wire::Chat, None, Inputs::TEXT_AND_IMAGE, &messages, &tools);
    let wire_messages = body.get("messages").and_then(Value::as_array).unwrap();
    let mut after_tool = wire_messages
        .iter()
        .skip_while(|entry| entry.get("role").and_then(Value::as_str) != Some("tool"));
    let tool_msg = after_tool.next().unwrap().to_string();
    assert!(tool_msg.contains(OUTPUT), "{tool_msg}");
    assert!(
        !tool_msg.contains("image_url"),
        "tool msg stays text-only: {tool_msg}"
    );

    let next_msg = after_tool.next().unwrap();
    assert_eq!(next_msg.get("role").and_then(Value::as_str), Some("user"));
    assert!(next_msg.to_string().contains("image_url"), "{next_msg}");
}

#[test]
fn tool_pictures_keep_messages_inline_and_downgrade_when_unsupported() {
    let schema = json!({"type": "object", "properties": {"path": {"type": "string"}}});
    let tools = [ToolSpec {
        name: "image",
        description: "Inspect an image file",
        parameters: &schema,
    }];
    let messages = tool_conversation(vec![
        Part::text(OUTPUT),
        Part::media(sample(MediaType::Png, Some("shot.png"))),
    ]);
    let messages_body = encode_wire_with_tools(
        Wire::Messages,
        None,
        Inputs::TEXT_AND_IMAGE,
        &messages,
        &tools,
    )
    .to_string();
    assert!(
        messages_body.contains("\"type\":\"image\""),
        "{messages_body}"
    );

    let text_only_body =
        encode_wire_with_tools(Wire::Chat, None, Inputs::TEXT, &messages, &tools).to_string();
    assert!(!text_only_body.contains("image_url"), "{text_only_body}");
    assert!(
        text_only_body
            .contains("[image \\\"shot.png\\\" not sent: this request cannot carry image]"),
        "{text_only_body}"
    );

    let gif_tool = tool_conversation(vec![
        Part::text(OUTPUT),
        Part::media(sample(MediaType::Gif, Some("spin.gif"))),
    ]);
    let gemini_gif =
        encode_wire_with_tools(Wire::Gemini, None, Inputs::ALL, &gif_tool, &tools).to_string();
    assert!(!gemini_gif.contains("\"inlineData\""), "{gemini_gif}");
    assert!(
        gemini_gif.contains("[image \\\"spin.gif\\\" not sent: this request cannot carry image]"),
        "{gemini_gif}"
    );
}

// A tool's non-image media becomes the not-sent line even when the model lists that kind.
#[test]
fn a_tools_media_that_is_not_a_picture_becomes_one_line_of_text() {
    let schema = json!({"type": "object"});
    let tools = [ToolSpec {
        name: "image",
        description: "Inspect a file",
        parameters: &schema,
    }];
    let messages = tool_conversation(vec![
        Part::text(OUTPUT),
        Part::media(sample(MediaType::Pdf, Some("q3.pdf"))),
    ]);

    let body = encode_wire_with_tools(
        Wire::Messages,
        None,
        Inputs::TEXT_AND_IMAGE.with(Kind::Pdf),
        &messages,
        &tools,
    )
    .to_string();

    assert!(body.contains(OUTPUT), "{body}");
    assert!(!body.contains("\"document\""), "{body}");
    assert!(
        body.contains("[pdf \\\"q3.pdf\\\" not sent: this request cannot carry pdf]"),
        "{body}"
    );
}

#[test]
fn canonical_encoding_and_context_document_carry_media_parts() {
    let messages = vec![
        Message::user_parts(vec![
            Part::text("check"),
            Part::media(sample(MediaType::Png, Some("a.png"))),
            Part::media(sample(MediaType::Pdf, Some("b.pdf"))),
        ]),
        Message::Assistant {
            text: String::new(),
            calls: vec![Call {
                id: CALL_ID.to_owned(),
                name: "image".to_owned(),
                arguments: json!({}),
            }],
            replay: Replay::default(),
        },
        Message::ToolResult {
            call_id: CALL_ID.to_owned(),
            parts: vec![
                Part::text("ok"),
                Part::media(sample(MediaType::Png, None)),
                Part::media(sample(MediaType::Pdf, Some("c.pdf"))),
            ],
        },
    ];
    let turn = Request {
        model: MODEL,
        instructions: "inst",
        messages: &messages,
        tools: &[],
        cache_key: "",
        max_output_tokens: None,
        reasoning_effort: None,
        single_attempt: false,
    };
    let built = canonical(&turn).unwrap();
    // Preamble plus the three conversation messages (user, assistant, tool result).
    assert_eq!(built.chat_history.len(), 4);
    let doc = context_document(&messages).unwrap();
    assert!(doc.contains("c.pdf"), "{doc}");
}
