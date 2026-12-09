//! Bound each physical call after the SDK assembles the complete input.

use rig_core::completion::CompletionRequest;

use super::route::Route;
use crate::Request;
use crate::error::Result;

/// What a model without a local tokenizer is estimated at, in percent of its
/// `o200k_base` count.
///
/// Claude, Gemini and the open-weight models publish no `tiktoken` vocabulary,
/// and their own vocabularies cut text into more pieces than `o200k_base` on
/// some content. Compaction fires at 90 percent of the estimate and the usable
/// ceiling is 95 percent of the window in agentsfleet, which this crate was
/// written for, so a quarter of headroom keeps a model whose vocabulary
/// makes up to about a third more tokens inside its window.
/// Provisional: the `model_input_calibration` trace records this estimate
/// beside the provider's reported input, and per-model ratios read from it
/// replace the one number.
const PROXY_HEADROOM_PERCENT: usize = 125;

/// See [`PROXY_HEADROOM_PERCENT`].
const PERCENT: usize = 100;

/// Exact for a model `tiktoken-rs` resolves, otherwise the `o200k_base` count
/// raised by a quarter. Billing uses the provider's usage.
#[must_use]
pub fn input_tokens(model: &str, text: &str) -> usize {
    tiktoken_rs::bpe_for_model(model).map_or_else(
        |_unresolved| {
            tiktoken_rs::o200k_base_singleton()
                .encode_ordinary(text)
                .len()
                .saturating_mul(PROXY_HEADROOM_PERCENT)
                .div_ceil(PERCENT)
        },
        |encoding| encoding.encode_ordinary(text).len(),
    )
}

/// What each message of the history adds to the encoded body's count: the
/// framing tokens a provider wraps around every message.
const PER_MESSAGE: usize = 32;

/// The input tokens `request` costs in the canonical chat shape, for a model
/// with no wire of its own to measure on, such as a scripted one.
///
/// # Errors
/// A call names no tool, or a result answers no call before it.
pub fn estimate(request: Request<'_>) -> Result<u64> {
    let body = super::request::request(super::Api::Chat, &request)?;
    let text = serde_json::to_string(&body).map_err(crate::Error::unreadable)?;
    let tokens = input_tokens(request.model, &text)
        .saturating_add(body.chat_history.len().saturating_mul(PER_MESSAGE));
    Ok(u64::try_from(tokens).unwrap_or(u64::MAX))
}

pub(super) fn measure_encoded(model: &str, body: &[u8], messages: usize) -> u64 {
    let tokens = std::str::from_utf8(body).map_or(body.len(), |text| input_tokens(model, text));
    let tokens = tokens.saturating_add(messages.saturating_mul(PER_MESSAGE));
    u64::try_from(tokens).unwrap_or(u64::MAX)
}

impl Route {
    /// Estimate the complete streaming request, including schemas and opaque replay.
    ///
    /// # Errors
    /// The selected wire cannot encode the request.
    pub(crate) fn measure_input(&self, model: &str, request: &CompletionRequest) -> Result<u64> {
        let body = self.input_bytes(model, request)?;
        Ok(measure_encoded(model, &body, request.chat_history.len()))
    }

    pub(super) fn input_bytes(&self, model: &str, request: &CompletionRequest) -> Result<Vec<u8>> {
        let encoded = self.encode_stream(model, request.clone())?;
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
#[test]
fn the_canonical_estimate_includes_the_prompt_and_history() -> Result<()> {
    use crate::Message;

    let short = [Message::User("hello".into())];
    let long = [Message::User("hello world ".repeat(200))];
    let request = |messages| Request {
        model: "gpt-4o",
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
