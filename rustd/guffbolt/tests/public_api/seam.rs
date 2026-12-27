//! The seam types guffbolt-ai owns, read through guffbolt: each `guffbolt::`
//! path still names them, and a conversation saved with `Part::Media` reads
//! back byte for byte.

use guffbolt::DriveState;
use guffbolt::agents::Status;
use serde_json::json;

/// A root's state with one child carrying a provider replay record and a tool
/// result with text and media parts.
const SAVED: &str = r#"{"answers":["A red square."],"completed_steps":2,"children":{"next":1,"started":1,"children":[{"id":1,"parent":0,"depth":1,"calls":1,"tools":["read"],"status":{"Done":"A red square."},"transcript":[{"User":{"parts":[{"Text":"Describe the logo."}]}},{"Assistant":{"text":"","calls":[{"id":"call-1","name":"read","arguments":{"path":"logo.png"}}],"replay":{"content":[{"type":"thinking","thinking":"Open the file first.","signature":"sig-1"}]}}},{"ToolResult":{"call_id":"call-1","parts":[{"Text":"logo.png, 4 bytes"},{"Media":{"media_type":"Png","data":[137,80,78,71]}}]}},{"Assistant":{"text":"A red square.","calls":[],"replay":null}}],"state":{"answers":["A red square."],"completed_steps":2}}]}}"#;

#[test]
fn a_drive_state_with_media_parts_round_trips() {
    let state: DriveState = serde_json::from_str(SAVED).expect("the saved state reads");

    let child = state.children().children.first().expect("one saved child");
    assert_eq!(child.status, Status::Done("A red square.".to_owned()));
    let replay = match child.transcript.get(1) {
        Some(guffbolt::Message::Assistant { replay, .. }) => Some(replay.record()),
        _ => None,
    };
    assert_eq!(
        replay.and_then(|record| record.pointer("/content/0/signature")),
        Some(&json!("sig-1")),
        "the provider's record reads back unopened"
    );
    let media = match child.transcript.get(2) {
        Some(guffbolt::Message::ToolResult { parts, .. }) => {
            parts.iter().find_map(guffbolt::Part::as_media)
        }
        _ => None,
    };
    assert_eq!(
        media.map(|media| (media.media_type, media.data.as_ref())),
        Some((guffbolt::MediaType::Png, [137, 80, 78, 71].as_slice())),
        "the read's result carries its media part"
    );
    assert_eq!(
        serde_json::to_string(&state).expect("the state encodes"),
        SAVED,
        "it writes back byte for byte"
    );
}
