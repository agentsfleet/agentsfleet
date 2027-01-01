//! Pure evidence serialization and streaming SHA-256 measurement helpers.

use crate::Result;
use guffbolt::{Message, Part};
use std::collections::HashMap;

/// Streams `value` as compact JSON directly into SHA-256 + a byte counter,
/// avoiding allocating a multi-megabyte `Vec<u8>` solely to hash and measure it.
pub(super) fn digest_and_len(value: &serde_json::Value) -> Result<(String, usize)> {
    struct ByteCount(usize);
    impl std::io::Write for ByteCount {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.saturating_add(buf.len());
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut writer = af_crypto::digest::Sha256Writer::new(ByteCount(0));
    serde_json::to_writer(&mut writer, value)?;
    let _flushed = std::io::Write::flush(&mut writer);
    let (hash, counter) = writer.finish();
    Ok((hex::encode(hash), counter.0))
}

/// Credit a result to the unique issuing call in its assistant step. A restored
/// or malformed transcript can lack a matching call; its output is still evidence.
pub(super) fn completed_group(messages: &[Message]) -> Vec<serde_json::Value> {
    let mut pending = HashMap::new();
    let mut group = Vec::with_capacity(messages.len());
    for message in messages {
        let entry = match message {
            Message::User { parts } => {
                let text = joined_text(parts);
                serde_json::json!({ "role": "user", "text": text })
            }
            Message::Assistant { text, calls, .. } => {
                pending.clear();
                for call in calls.iter().filter(|call| !call.id.is_empty()) {
                    pending
                        .entry(call.id.as_str())
                        .and_modify(|name| *name = None)
                        .or_insert_with(|| (!call.name.is_empty()).then_some(call.name.as_str()));
                }
                let calls: Vec<_> = calls
                    .iter()
                    .map(|call| {
                        serde_json::json!({
                            "call_id": call.id, "name": call.name, "arguments": call.arguments
                        })
                    })
                    .collect();
                serde_json::json!({ "role": "assistant", "text": text, "calls": calls })
            }
            Message::ToolResult { call_id, parts } => {
                let output = joined_text(parts);
                pending.remove(call_id.as_str()).flatten().map_or_else(
                    || serde_json::json!({ "role": "tool", "call_id": call_id, "output": output }),
                    |name| {
                        serde_json::json!({ "role": "tool", "call_id": call_id, "name": name, "output": output })
                    },
                )
            }
        };
        group.push(entry);
    }
    group
}

fn joined_text(parts: &[Part]) -> String {
    parts
        .iter()
        .filter_map(Part::as_text)
        .collect::<Vec<_>>()
        .join("\n")
}
