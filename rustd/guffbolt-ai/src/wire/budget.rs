//! Bound each physical call after the SDK assembles the complete input.

use rig_core::completion::CompletionRequest;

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
    let body = super::request::request(super::Api::Chat, &request)?;
    let text = serde_json::to_string(&body).map_err(crate::Error::unreadable)?;
    Ok(widen(input_tokens(&text)))
}

fn widen(tokens: usize) -> u64 {
    u64::try_from(tokens).unwrap_or(u64::MAX)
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
        let mut request = request.clone();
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
#[test]
fn the_canonical_estimate_includes_the_prompt_and_history() -> Result<()> {
    use crate::Message;

    let short = [Message::User("hello".into())];
    let long = [Message::User("hello world ".repeat(200))];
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
