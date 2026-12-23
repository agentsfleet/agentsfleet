//! Preserve provider replay data only for content the runtime kept unchanged.

use crate::Replay;
use rig_core::message::{AssistantContent, AssistantMessage};
use serde::Deserialize as _;

use crate::Error;
use crate::error::Result;

/// The assistant message a turn's replay recorded: the one this crate wrote
/// at the turn's end, or none for a turn no provider recorded, which then
/// replays from its canonical text and calls.
///
/// # Errors
/// The record is not an assistant message rig can read: a replay this crate
/// did not write fails the request rather than going out without it.
pub(super) fn original(replay: &Replay) -> Result<AssistantMessage> {
    if replay.is_empty() {
        return Ok(AssistantMessage::default());
    }
    AssistantMessage::deserialize(replay.record()).map_err(Error::unreadable)
}

/// Restore native items, ordering and origin without undoing secret scrubbing.
pub(super) fn restore(
    original: &AssistantMessage,
    text: &str,
    mut canonical: Vec<AssistantContent>,
) -> AssistantMessage {
    let same_text = original
        .content
        .iter()
        .filter_map(|part| match part {
            AssistantContent::Text(text) => Some(text.text.bytes()),
            _ => None,
        })
        .flatten()
        .eq(text.bytes());
    let mut restored = Vec::new();
    for block in &original.content {
        match block {
            AssistantContent::Text(_) if same_text => {
                restored.push(block.clone());
                canonical.retain(|part| !matches!(part, AssistantContent::Text(_)));
            }
            AssistantContent::Text(_) => {}
            AssistantContent::ToolCall(call) => {
                // By wire spelling: a call rig identified locally comes back
                // through the loop as a wire id of the same text, and the two
                // compare unequal as `CallId`s.
                if let Some(index) = canonical.iter().position(|part| {
                    matches!(part,
                    AssistantContent::ToolCall(candidate) if candidate.id.wire() == call.id.wire())
                }) {
                    let replacement = canonical.remove(index);
                    restored.push(if same_call(&replacement, call) {
                        block.clone()
                    } else {
                        replacement
                    });
                }
            }
            _ => restored.push(block.clone()),
        }
    }
    restored.extend(canonical);
    AssistantMessage::new(restored)
        .with_origin(original.origin.clone())
        .with_stop(original.stop.clone())
}

/// The runtime kept `call` as the provider sent it: the same name and
/// arguments, whatever spelling of its identity came back.
fn same_call(replacement: &AssistantContent, call: &rig_core::message::ToolCall) -> bool {
    matches!(replacement, AssistantContent::ToolCall(kept) if kept.function == call.function)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rig_core::message::ToolName;
    use serde_json::json;

    #[test]
    fn replay_keeps_unchanged_calls_and_uses_scrubbed_text_and_arguments()
    -> Result<(), Box<dyn std::error::Error>> {
        let name = ToolName::new("lookup")?;
        let kept = AssistantContent::tool_call("keep", name.clone(), json!({"query":"public"}));
        let replaced =
            AssistantContent::tool_call("change", name.clone(), json!({"query":"clean"}));
        let native = AssistantMessage::new(vec![
            AssistantContent::text("private answer"),
            kept.clone(),
            AssistantContent::tool_call("change", name.clone(), json!({"query":"private"})),
            AssistantContent::tool_call("removed", name, json!({})),
        ]);

        let restored = restore(
            &native,
            "public answer",
            vec![
                AssistantContent::text("public answer"),
                kept.clone(),
                replaced.clone(),
            ],
        );

        assert_eq!(
            serde_json::to_value(restored.content)?,
            serde_json::to_value([kept, replaced, AssistantContent::text("public answer")])?
        );
        Ok(())
    }

    #[test]
    fn a_scrubbed_call_whose_arguments_were_never_json_replaces_the_original()
    -> Result<(), Box<dyn std::error::Error>> {
        let name = ToolName::new("lookup")?;
        let written = |text: &str| AssistantContent::tool_call("call", name.clone(), json!(text));
        let native = AssistantMessage::new(vec![written("key=sk-live")]);

        let restored = restore(&native, "", vec![written("key=[masked]")]);

        assert_eq!(restored.content, [written("key=[masked]")]);
        Ok(())
    }
}
