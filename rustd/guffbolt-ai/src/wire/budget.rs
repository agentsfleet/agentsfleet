//! Bound each physical call after the SDK assembles the complete input.

use std::sync::Arc;

use rig_core::completion::CompletionRequest;
use rig_core::message::{
    DocumentData, DocumentSourceKind, Message as RigMessage, ToolResultContent, UserContent,
};

use super::media::PROBE_BASE64;
use super::route::Route;
use crate::Request;
use crate::error::Result;

/// UTF-8 bytes per estimated token, about what provider vocabularies average
/// on prose and code.
///
/// JSON and most scripts but Latin take fewer, so the estimate can run low. An
/// embedder corrects it by the usage the provider reports, and
/// [`Error::is_context_full`](crate::Error::is_context_full) tells a request
/// that was still too long. Billing uses that usage; the
/// `model_input_calibration` trace records this estimate beside it.
const BYTES_PER_TOKEN: usize = 4;

/// The input tokens `text` is estimated at, from its UTF-8 length alone.
#[must_use]
pub const fn input_tokens(text: &str) -> usize {
    text.len().div_ceil(BYTES_PER_TOKEN)
}

/// The input tokens `request` costs in the canonical chat shape, for a model
/// with no wire of its own to measure on, such as a scripted one.
///
/// # Errors
/// A call names no tool, or a result answers no call before it.
pub fn estimate(request: Request<'_>) -> Result<u64> {
    struct ByteCounter(usize);
    impl std::io::Write for ByteCounter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.saturating_add(buf.len());
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let body = super::request::canonical_for_measure(&request)?;
    let mut counter = ByteCounter(0);
    serde_json::to_writer(&mut counter, &body).map_err(crate::Error::unreadable)?;
    let _flushed = std::io::Write::flush(&mut counter);
    Ok(widen(counter.0.div_ceil(BYTES_PER_TOKEN)))
}

fn widen(tokens: usize) -> u64 {
    u64::try_from(tokens).unwrap_or(u64::MAX)
}

/// Replaces inline binary base64 payloads with [`PROBE_BASE64`] before counting
/// wire bytes as UTF-8 text tokens, without cloning large base64 strings.
/// Providers tokenize images, documents, audio and video by visual patches,
/// pages or duration — never by the length of their base64 — so counting
/// megabytes of base64 as text inflates a 2048 px picture past a 128k context
/// window and loops compaction.
fn without_media_bytes(request: &CompletionRequest) -> CompletionRequest {
    let mut trimmed = request.clone();
    for entry in &mut trimmed.chat_history {
        if let RigMessage::User { content } = entry.as_ref()
            && content.iter().any(has_base64)
        {
            *entry = Arc::new(RigMessage::User {
                content: content.iter().map(scrub_user_content).collect(),
            });
        }
    }
    trimmed
}

fn has_base64(item: &UserContent) -> bool {
    match item {
        UserContent::Image(image) => matches!(image.data, DocumentSourceKind::Base64(_)),
        UserContent::Document(doc) => {
            matches!(doc.data, DocumentData::File(DocumentSourceKind::Base64(_)))
        }
        UserContent::Audio(audio) => matches!(audio.data, DocumentSourceKind::Base64(_)),
        UserContent::Video(video) => matches!(video.data, DocumentSourceKind::Base64(_)),
        UserContent::ToolResult(result) => result.content.iter().any(|part| {
            matches!(
                part,
                ToolResultContent::Image(img) if matches!(img.data, DocumentSourceKind::Base64(_))
            )
        }),
        UserContent::Text(_) => false,
    }
}

fn scrub_source(source: &DocumentSourceKind) -> DocumentSourceKind {
    match source {
        DocumentSourceKind::Base64(_) => DocumentSourceKind::Base64(PROBE_BASE64.to_owned()),
        other => other.clone(),
    }
}

fn scrub_image(image: &rig_core::message::Image) -> rig_core::message::Image {
    rig_core::message::Image {
        data: scrub_source(&image.data),
        media_type: image.media_type.clone(),
        detail: image.detail.clone(),
        native: image.native.clone(),
    }
}

fn scrub_user_content(item: &UserContent) -> UserContent {
    match item {
        UserContent::Image(image) => UserContent::Image(scrub_image(image)),
        UserContent::Document(doc) => UserContent::Document(rig_core::message::DocumentContent {
            data: match &doc.data {
                DocumentData::File(source) => DocumentData::File(scrub_source(source)),
                other @ DocumentData::Text(_) => other.clone(),
            },
            media_type: doc.media_type.clone(),
            additional_params: doc.additional_params.clone(),
        }),
        UserContent::Audio(audio) => UserContent::Audio(rig_core::message::Audio {
            data: scrub_source(&audio.data),
            media_type: audio.media_type.clone(),
        }),
        UserContent::Video(video) => UserContent::Video(rig_core::message::Video {
            data: scrub_source(&video.data),
            media_type: video.media_type.clone(),
            additional_params: video.additional_params.clone(),
        }),
        UserContent::ToolResult(result) => {
            let content = result
                .content
                .iter()
                .map(|part| match part {
                    ToolResultContent::Image(image) => ToolResultContent::Image(scrub_image(image)),
                    other => other.clone(),
                })
                .collect();
            UserContent::ToolResult(rig_core::message::ToolResult {
                call: result.call.clone(),
                name: result.name.clone(),
                content,
                is_error: result.is_error,
            })
        }
        UserContent::Text(text) => UserContent::Text(text.clone()),
    }
}

impl Route {
    /// Estimate the complete streaming request, including schemas and opaque replay.
    ///
    /// # Errors
    /// The selected wire cannot encode the request.
    pub(crate) fn measure_input(&self, model: &str, request: &CompletionRequest) -> Result<u64> {
        let body = self.input_bytes(model, without_media_bytes(request))?;
        Ok(widen(body.len().div_ceil(BYTES_PER_TOKEN)))
    }

    /// Estimate a request already built with [`PROBE_BASE64`] media placeholders.
    ///
    /// # Errors
    /// The selected wire cannot encode the request.
    pub(crate) fn measure_probed(&self, model: &str, request: CompletionRequest) -> Result<u64> {
        let body = self.input_bytes(model, request)?;
        Ok(widen(body.len().div_ceil(BYTES_PER_TOKEN)))
    }

    /// The body as sent, carrying the model's whole output allowance: the
    /// allowance written later is never larger, so its field never encodes
    /// longer than the one measured here.
    fn input_bytes(&self, model: &str, mut request: CompletionRequest) -> Result<Vec<u8>> {
        request.max_tokens = Some(u64::from(self.max_output_tokens()));
        let encoded = self.encode_stream(model, request)?;
        Ok(super::json::json_request(encoded.request)?.into_body())
    }
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;

    use super::*;
    use crate::{Media, MediaType, Message, Part};

    #[test]
    fn the_canonical_estimate_includes_the_prompt_and_history() -> Result<()> {
        let short = [Message::user("hello")];
        let long = [Message::user("hello world ".repeat(200))];
        let request = |messages| Request {
            model: "sample-model",
            instructions: "Answer briefly.",
            messages,
            tools: &[],
            cache_key: "",
            max_output_tokens: None,
            reasoning_effort: None,
            single_attempt: false,
        };
        let baseline = estimate(request(&short))?;
        assert!(baseline > 0);
        assert!(estimate(request(&long))? > baseline);
        Ok(())
    }

    #[test]
    fn inline_media_payload_size_does_not_inflate_the_canonical_estimate() -> Result<()> {
        use crate::{Call, Replay};
        let build = |len: usize| {
            [
                Message::user_parts(vec![
                    Part::text("describe"),
                    Part::media(Media::new(MediaType::Jpeg, Bytes::from(vec![0xFF; len]))),
                    Part::media(Media::new(MediaType::Pdf, Bytes::from(vec![b'%'; len]))),
                    Part::media(Media::new(MediaType::Wav, Bytes::from(vec![b'R'; len]))),
                    Part::media(Media::new(MediaType::Mp4, Bytes::from(vec![0; len]))),
                ]),
                Message::Assistant {
                    text: String::new(),
                    calls: vec![Call {
                        id: "c1".to_owned(),
                        name: "image".to_owned(),
                        arguments: serde_json::json!({}),
                    }],
                    replay: Replay::default(),
                },
                Message::ToolResult {
                    call_id: "c1".to_owned(),
                    parts: vec![
                        Part::text("attached"),
                        Part::media(Media::new(MediaType::Png, Bytes::from(vec![0x89; len]))),
                    ],
                },
            ]
        };
        let (tiny, huge) = (build(8), build(256 * 1024));
        let req = |messages| Request {
            model: "sample-model",
            instructions: "Answer briefly.",
            messages,
            tools: &[],
            cache_key: "",
            max_output_tokens: None,
            reasoning_effort: None,
            single_attempt: false,
        };
        assert_eq!(estimate(req(&tiny))?, estimate(req(&huge))?);
        assert_eq!(
            without_media_bytes(&crate::wire::request::canonical(&req(&huge))?),
            crate::wire::request::canonical_for_measure(&req(&huge))?
        );
        Ok(())
    }

    #[test]
    fn measure_probed_matches_measure_input_for_large_inline_media() -> Result<()> {
        let messages = [Message::user_parts(vec![
            Part::text("describe"),
            Part::media(Media::new(
                MediaType::Png,
                Bytes::from(vec![0x89; 256 * 1024]),
            )),
        ])];
        let request = Request {
            model: "claude-sonnet-4-6",
            instructions: "Answer briefly.",
            messages: &messages,
            tools: &[],
            cache_key: "",
            max_output_tokens: None,
            reasoning_effort: None,
            single_attempt: false,
        };
        let route = Route::new(
            crate::wire::Api::Messages,
            "https://api.anthropic.com",
            None,
            4_096,
            200_000,
        )?;
        let full = crate::wire::request::request(&route, crate::Inputs::ALL, &request)?;
        let probed =
            crate::wire::request::request_for_measure(&route, crate::Inputs::ALL, &request)?;
        assert_eq!(
            route.measure_input("claude-sonnet-4-6", &full)?,
            route.measure_probed("claude-sonnet-4-6", probed)?,
        );
        Ok(())
    }

    #[test]
    fn non_base64_media_and_text_documents_are_left_unchanged() {
        let url_img = UserContent::Image(rig_core::message::Image {
            data: DocumentSourceKind::Url("https://example.test/a.png".to_owned()),
            ..Default::default()
        });
        let text_doc = UserContent::Document(rig_core::message::DocumentContent {
            data: DocumentData::Text("inline".to_owned()),
            media_type: None,
            additional_params: None,
        });
        assert!(!has_base64(&url_img) && !has_base64(&text_doc));
        assert_eq!(scrub_user_content(&url_img), url_img);
        assert_eq!(scrub_user_content(&text_doc), text_doc);
        let audio = UserContent::Audio(rig_core::message::Audio {
            data: DocumentSourceKind::Base64("AAAA".to_owned()),
            ..Default::default()
        });
        let video = UserContent::Video(rig_core::message::Video {
            data: DocumentSourceKind::Base64("AAAA".to_owned()),
            ..Default::default()
        });
        assert!(has_base64(&audio) && has_base64(&video));
    }
}
