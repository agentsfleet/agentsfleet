//! Input counts for admitting a request and measuring the estimate against usage.

use std::time::Instant;

use aws_lc_rs::digest::{SHA256, digest};
use rig_core::completion::{CompletionRequest, Usage};

use super::observe::Calibration;
use super::route::{Api, Route};
use crate::error::{ErrorKind, Result};

const MESSAGES: &str = "messages";

/// The measurement made while opening one physical attempt.
#[derive(Debug)]
pub(crate) struct InputCount {
    tokens: u64,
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
        started: Instant,
    ) -> Result<Self> {
        let measure_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        let identity = serde_json::to_vec(&(route.settings(), model, route.context_tokens()))?;
        Ok(Self {
            tokens,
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

    /// Tells `observer` the measurement beside the input the provider
    /// reported in `usage`, when it reported one.
    pub(crate) fn observe(&self, usage: &Usage, observer: Option<&dyn super::Observer>) {
        if let (Some(actual_input_tokens), Some(observer)) = (usage.input_tokens, observer) {
            observer.input_measured(&Calibration {
                route_id: &self.route,
                model_id: &self.model,
                provider_api: self.api,
                request_kind: self.kind,
                measured_input_tokens: self.tokens,
                actual_input_tokens,
                measure_us: self.measure_us,
            });
        }
    }
}

impl Route {
    /// Estimates the complete selected wire from its encoded length, with no
    /// network request.
    ///
    /// # Errors
    /// The provider wire cannot encode this request.
    pub(crate) fn input_count(
        &self,
        model: &str,
        request: &CompletionRequest,
    ) -> Result<InputCount> {
        let started = Instant::now();
        let tokens = self.measure_input(model, request)?;
        InputCount::new(self, model, request, tokens, started)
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
