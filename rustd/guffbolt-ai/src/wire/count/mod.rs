//! Input counts for admitting a request and measuring the estimate against usage.

mod messages;
mod native;

pub(crate) use native::{COUNT_REPLY_BYTES, COUNT_TIMEOUT};

use std::time::Instant;

use aws_lc_rs::digest::{SHA256, digest};
use rig_core::completion::{CompletionRequest, Usage};

use super::budget::measure_encoded;
use super::observe::Calibration;
use super::route::{Api, Route};
use super::stream::TurnControl;
use super::transport::HttpTransport;
use crate::error::{ErrorKind, Result};

// The input estimate uses the fast path below 70% of the model's window.
const CONFIRM_PERCENT: u64 = 70;
const MESSAGES: &str = "messages";

/// The measurement made while opening one physical attempt.
#[derive(Debug)]
pub(crate) struct InputCount {
    tokens: u64,
    method: &'static str,
    route: String,
    model: String,
    api: &'static str,
    kind: &'static str,
    measure_us: u64,
}

impl InputCount {
    fn new(
        route: &Route,
        model: &str,
        request: &CompletionRequest,
        tokens: u64,
        method: &'static str,
        started: Instant,
    ) -> Result<Self> {
        let measure_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        let identity = serde_json::to_vec(&(route.settings(), model, route.context_tokens()))?;
        Ok(Self {
            tokens,
            method,
            measure_us,
            route: hex::encode(digest(&SHA256, &identity)),
            model: hex::encode(digest(&SHA256, model.as_bytes())),
            api: match route.api() {
                Api::Chat => "chat",
                Api::Responses => "responses",
                Api::Messages => MESSAGES,
                Api::Gemini => "gemini",
                Api::Ollama => "ollama",
            },
            kind: if request.tools.is_empty() {
                MESSAGES
            } else {
                "tools"
            },
        })
    }

    /// Input allowance measured before this physical attempt.
    #[cfg(test)]
    #[must_use]
    pub(crate) const fn tokens(&self) -> u64 {
        self.tokens
    }

    /// Distinguishes provider confirmation from local approximations.
    #[cfg(test)]
    #[must_use]
    pub(crate) const fn method(&self) -> &'static str {
        self.method
    }

    /// Tells `observer` the measurement beside the input the provider
    /// reported in `usage`, when it reported one.
    pub(crate) fn observe(&self, usage: &Usage, observer: Option<&dyn super::Observer>) {
        if let (Some(actual_input_tokens), Some(observer)) = (usage.input_tokens, observer) {
            observer.input_measured(&Calibration {
                route_id: &self.route,
                model_id: &self.model,
                provider_api: self.api,
                request_kind: self.kind,
                method: self.method,
                measured_input_tokens: self.tokens,
                actual_input_tokens,
                measure_us: self.measure_us,
            });
        }
    }
}

impl Route {
    /// Measures the complete selected wire, without a network request or input cache.
    ///
    /// # Errors
    /// The provider wire cannot encode this request.
    #[cfg(test)]
    pub(crate) fn input_count(
        &self,
        model: &str,
        request: &CompletionRequest,
    ) -> Result<InputCount> {
        let started = Instant::now();
        let tokens = self.measure_input(model, request)?;
        InputCount::new(self, model, request, tokens, local_method(model), started)
    }

    /// Estimates input from its encoded length, with a second measurement near capacity.
    ///
    /// # Errors
    /// Count failure, cancellation or deadline aborts admission rather than inventing a count.
    pub(crate) async fn confirm_input(
        &self,
        model: &str,
        key: &str,
        request: &CompletionRequest,
        transport: &HttpTransport,
        control: &TurnControl,
    ) -> Result<InputCount> {
        let started = Instant::now();
        let body = self.input_bytes(model, request)?;
        // Two UTF-8 bytes per token is a conservative fast-path upper bound across
        // JSON punctuation, short words (e.g. `"x "`), and dense code below 70% capacity.
        let estimate = u64::try_from(body.len() / 2).unwrap_or(u64::MAX);
        let (tokens, method) =
            if estimate.saturating_mul(100) < u64::from(self.context_tokens()) * CONFIRM_PERCENT {
                (estimate, "byte_estimate")
            } else if let Some(native) = native::native(self) {
                let tokens =
                    native::count(native, self, model, key, request, transport, control).await?;
                (tokens, "provider_count")
            } else {
                (
                    measure_encoded(model, &body, request.chat_history.len()),
                    local_method(model),
                )
            };
        InputCount::new(self, model, request, tokens, method, started)
    }

    /// Clips the output budget to the space left after counting this request's input.
    ///
    /// # Errors
    /// The input already fills the context window.
    pub(crate) fn bound_counted_output(
        &self,
        mut request: CompletionRequest,
        count: &InputCount,
    ) -> Result<CompletionRequest> {
        let remaining = u64::from(self.context_tokens()).saturating_sub(count.tokens);
        if remaining == 0 {
            return Err(ErrorKind::ContextLimit.into());
        }
        request.max_tokens = Some(
            u64::from(self.max_output_tokens())
                .min(request.max_tokens.unwrap_or(u64::MAX))
                .min(remaining),
        );
        Ok(request)
    }
}

fn local_method(model: &str) -> &'static str {
    if tiktoken_rs::bpe_for_model(model).is_ok() {
        "tokenizer_estimate"
    } else {
        "o200k_proxy_estimate"
    }
}
