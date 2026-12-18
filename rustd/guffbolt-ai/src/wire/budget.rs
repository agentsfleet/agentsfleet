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

/// UTF-8 bytes per estimated token. Provider vocabularies average three to
/// four bytes a token on JSON, prose and code, so two counts high and keeps a
/// request inside its window without a tokenizer or a count request. Billing
/// uses the provider's usage; the `model_input_calibration` trace records this
/// estimate beside it.
const BYTES_PER_TOKEN: usize = 2;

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
    let body = without_media_bytes(&super::request::canonical(&request)?);
    let text = serde_json::to_string(&body).map_err(crate::Error::unreadable)?;
    Ok(widen(input_tokens(&text)))
}

fn widen(tokens: usize) -> u64 {
    u64::try_from(tokens).unwrap_or(u64::MAX)
}

/// Replaces inline binary base64 payloads with [`PROBE_BASE64`] before counting
/// wire bytes as UTF-8 text tokens. Providers tokenize images, documents, audio
/// and video by visual patches, pages or duration — never at 2 base64 bytes per
/// token — so counting megabytes of base64 as text inflates a 2048 px picture
/// past a 128k context window and loops compaction.
fn without_media_bytes(request: &CompletionRequest) -> CompletionRequest {
    let mut trimmed = request.clone();
    for entry in &mut trimmed.chat_history {
        if matches!(entry.as_ref(), RigMessage::User { .. }) {
            let mut owned = entry.as_ref().clone();
            scrub_message(&mut owned);
            *entry = Arc::new(owned);
        }
    }
    trimmed
}

fn scrub_message(message: &mut RigMessage) {
    if let RigMessage::User { content } = message {
        for item in content {
            scrub_user_content(item);
        }
    }
}

fn scrub_user_content(item: &mut UserContent) {
    match item {
        UserContent::Image(image) => scrub_source(&mut image.data),
        UserContent::Document(document) => {
            if let DocumentData::File(source) = &mut document.data {
                scrub_source(source);
            }
        }
        UserContent::Audio(audio) => scrub_source(&mut audio.data),
        UserContent::Video(video) => scrub_source(&mut video.data),
        UserContent::ToolResult(result) => {
            for part in &mut result.content {
                if let ToolResultContent::Image(image) = part {
                    scrub_source(&mut image.data);
                }
            }
        }
        UserContent::Text(_) => {}
    }
}

fn scrub_source(source: &mut DocumentSourceKind) {
    if let DocumentSourceKind::Base64(data) = source {
        data.clear();
        data.push_str(PROBE_BASE64);
    }
}

impl Route {
    /// Estimate the complete streaming request, including schemas and opaque replay.
    ///
    /// # Errors
    /// The selected wire cannot encode the request.
    pub(crate) fn measure_input(&self, model: &str, request: &CompletionRequest) -> Result<u64> {
        let body = self.input_bytes(model, request)?;
        Ok(widen(body.len().div_ceil(BYTES_PER_TOKEN)))
    }

    /// The body as sent, carrying the model's whole output allowance: the
    /// allowance written later is never larger, so its field never encodes
    /// longer than the one measured here.
    fn input_bytes(&self, model: &str, request: &CompletionRequest) -> Result<Vec<u8>> {
        let mut request = without_media_bytes(request);
        request.max_tokens = Some(u64::from(self.max_output_tokens()));
        let encoded = self.encode_stream(model, request)?;
        Ok(super::json::json_request(encoded.request)?.into_body())
    }

    /// Reserves input space before setting the physical call's output allowance.
    ///
    /// # Errors
    /// The SDK cannot encode the request or the complete input exhausts context.
    #[cfg(test)]
    pub(crate) fn bound_output(
        &self,
        model: &str,
        mut request: CompletionRequest,
    ) -> Result<CompletionRequest> {
        let input = self.measure_input(model, &request)?;
        let remaining = u64::from(self.context_tokens()).saturating_sub(input);
        if remaining == 0 {
            return Err(crate::error::ErrorKind::ContextLimit.into());
        }
        let output = u64::from(self.max_output_tokens())
            .min(request.max_tokens.unwrap_or(u64::MAX))
            .min(remaining);
        request.max_tokens = Some(output);
        Ok(request)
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
            single_attempt: false,
        };
        let baseline = estimate(request(&short))?;
        assert!(baseline > 0);
        assert!(estimate(request(&long))? > baseline);
        Ok(())
    }

    #[test]
    fn inline_media_payload_size_does_not_inflate_the_canonical_estimate() -> Result<()> {
        let build = |len: usize| {
            [Message::user_parts(vec![
                Part::text("describe"),
                Part::media(Media::new(MediaType::Jpeg, Bytes::from(vec![0xFF; len]))),
                Part::media(Media::new(MediaType::Pdf, Bytes::from(vec![b'%'; len]))),
                Part::media(Media::new(MediaType::Wav, Bytes::from(vec![b'R'; len]))),
                Part::media(Media::new(MediaType::Mp4, Bytes::from(vec![0; len]))),
            ])]
        };
        let tiny = build(8);
        let huge = build(256 * 1024);
        let req = |messages| Request {
            model: "sample-model",
            instructions: "Answer briefly.",
            messages,
            tools: &[],
            cache_key: "",
            max_output_tokens: None,
            single_attempt: false,
        };
        assert_eq!(estimate(req(&tiny))?, estimate(req(&huge))?);
        Ok(())
    }
}
