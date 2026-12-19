//! A provider's record is saved exactly as the provider wrote it, and media
//! types, input sets, and message parts round-trip cleanly.

use bytes::Bytes;
use serde_json::json;

use super::{Call, Inputs, Kind, Media, MediaType, Message, Part, Replay};

#[test]
fn a_provider_record_is_saved_as_the_provider_wrote_it() {
    let record =
        json!({"content": [{"type": "reasoning", "text": "kept"}], "origin": {"id": "msg_1"}});
    let message = Message::Assistant {
        text: "Done.".to_owned(),
        calls: vec![Call {
            id: "call-1".to_owned(),
            name: "read".to_owned(),
            arguments: json!({"path": "README.md"}),
        }],
        replay: Replay::new(record.clone()),
    };
    let saved = serde_json::to_value(&message).unwrap_or_default();
    assert_eq!(saved.pointer("/Assistant/replay"), Some(&record));
    assert_eq!(
        serde_json::from_value::<Message>(saved).ok(),
        Some(message),
        "it reads back whole"
    );
}

#[test]
fn a_step_no_provider_recorded_holds_no_record() {
    assert!(Replay::default().is_empty());
    assert!(!Replay::new(json!({"content": []})).is_empty());
}

#[test]
fn all_seventeen_media_types_map_to_their_names_and_kinds() {
    let expected = [
        (MediaType::Png, "image/png", Kind::Image),
        (MediaType::Jpeg, "image/jpeg", Kind::Image),
        (MediaType::Gif, "image/gif", Kind::Image),
        (MediaType::Webp, "image/webp", Kind::Image),
        (MediaType::Pdf, "application/pdf", Kind::Pdf),
        (MediaType::Wav, "audio/wav", Kind::Audio),
        (MediaType::Mp3, "audio/mpeg", Kind::Audio),
        (MediaType::Aiff, "audio/aiff", Kind::Audio),
        (MediaType::Aac, "audio/aac", Kind::Audio),
        (MediaType::Ogg, "audio/ogg", Kind::Audio),
        (MediaType::Flac, "audio/flac", Kind::Audio),
        (MediaType::Mp4Audio, "audio/mp4", Kind::Audio),
        (MediaType::Mp4, "video/mp4", Kind::Video),
        (MediaType::Mpeg, "video/mpeg", Kind::Video),
        (MediaType::QuickTime, "video/quicktime", Kind::Video),
        (MediaType::Webm, "video/webm", Kind::Video),
        (MediaType::Avi, "video/x-msvideo", Kind::Video),
    ];
    assert_eq!(MediaType::ALL.len(), expected.len());
    for (format, mime, kind) in expected {
        assert_eq!(format.media_type(), mime);
        assert_eq!(format.kind(), kind);
        assert_eq!(MediaType::from_media_type(mime), Some(format));
    }
    assert_eq!(MediaType::from_media_type("image/svg+xml"), None);
    assert_eq!(Kind::Text.to_string(), "text");
    assert_eq!(Kind::Image.to_string(), "image");
    assert_eq!(Kind::Pdf.to_string(), "pdf");
    assert_eq!(Kind::Audio.to_string(), "audio");
    assert_eq!(Kind::Video.to_string(), "video");
}

#[test]
fn inputs_set_operations_and_serde_enforce_text_and_uniqueness() {
    assert_eq!(Inputs::default(), Inputs::TEXT_AND_IMAGE);
    let collected: Inputs = [Kind::Pdf, Kind::Audio].into_iter().collect();
    assert!(collected.contains(Kind::Text));
    assert!(collected.contains(Kind::Pdf));
    assert!(collected.contains(Kind::Audio));
    assert!(!collected.contains(Kind::Image));
    assert_eq!(
        collected.intersect(Inputs::TEXT_AND_IMAGE.with(Kind::Pdf)),
        Inputs::TEXT.with(Kind::Pdf)
    );
    assert_eq!(format!("{collected:?}"), "[Text, Pdf, Audio]");

    let encoded = serde_json::to_value(Inputs::ALL).unwrap_or_default();
    assert_eq!(encoded, json!(["text", "image", "pdf", "audio", "video"]));
    assert_eq!(
        serde_json::from_value::<Inputs>(encoded).ok(),
        Some(Inputs::ALL)
    );

    assert!(
        serde_json::from_value::<Inputs>(json!(["image"]))
            .err()
            .is_some_and(|err| err.to_string().contains("text"))
    );
    assert!(
        serde_json::from_value::<Inputs>(json!(["text", "text"]))
            .err()
            .is_some_and(|err| err.to_string().contains("repeat"))
    );
}

#[test]
fn message_and_part_helpers_preserve_order_and_redact_bytes_in_debug() {
    let media = Media::new(MediaType::Pdf, Bytes::from_static(b"%PDF-1.7")).with_name("q3.pdf");
    assert_eq!(media.kind(), Kind::Pdf);
    let debug = format!("{media:?}");
    assert!(debug.contains("Pdf"), "{debug}");
    assert!(debug.contains("q3.pdf"), "{debug}");
    assert!(debug.contains("bytes: 8"), "{debug}");
    assert!(!debug.contains("%PDF"), "{debug}");

    let text_part = Part::text("hello");
    let media_part = Part::media(media.clone());
    assert_eq!(text_part.as_text(), Some("hello"));
    assert_eq!(text_part.as_media(), None);
    assert_eq!(media_part.as_text(), None);
    assert_eq!(media_part.as_media(), Some(&media));

    assert_eq!(
        Message::user("hello"),
        Message::user_parts(vec![Part::Text("hello".into())])
    );
    assert_eq!(
        Message::tool_result("call-1", "ok"),
        Message::ToolResult {
            call_id: "call-1".into(),
            parts: vec![Part::Text("ok".into())],
        }
    );
}

#[test]
fn merging_usage_preserves_each_counter_and_saturates() {
    use super::Usage;

    let mut total = Usage {
        input: u64::MAX,
        output: 1,
        ..Usage::default()
    };
    total += Usage {
        input: 1,
        output: 2,
        cached_input: 3,
        cache_write: 4,
        cache_write_5m: 5,
        cache_write_1h: 6,
    };
    assert_eq!(total.input, u64::MAX);
    assert_eq!(
        (
            total.output,
            total.cached_input,
            total.cache_write,
            total.cache_write_5m,
            total.cache_write_1h
        ),
        (3, 3, 4, 5, 6)
    );
}
