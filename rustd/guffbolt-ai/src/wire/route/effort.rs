//! Validate reasoning effort with the model's request encoder.

use super::{Api, Route};
use crate::error::{ErrorKind, Result};
use crate::wire::request;
use crate::{Inputs, Message, ReasoningEffort, Request};

impl Route {
    /// Allow the top-level `reasoning_effort` field on a reviewed Chat gateway.
    ///
    /// # Errors
    /// A named dialect or a different API owns its reasoning encoding.
    pub fn with_gateway_effort(mut self) -> Result<Self> {
        if self.api() != Api::Chat || self.settings.dialect.is_some() {
            return Err(ErrorKind::Dialect.into());
        }
        self.settings.gateway_effort = true;
        Ok(self)
    }

    /// Checks whether this route can encode an explicit effort for `model`.
    /// The probe uses a minimal text request and runs locally without credentials.
    ///
    /// # Errors
    /// The route cannot encode a request with this effort.
    pub fn validate_effort(&self, model: &str, effort: ReasoningEffort) -> Result<()> {
        let probe = Request {
            model,
            instructions: "",
            messages: &[Message::user("Check reasoning effort.")],
            tools: &[],
            cache_key: "",
            max_output_tokens: Some(self.max_output_tokens()),
            reasoning_effort: Some(effort),
            single_attempt: true,
        };
        self.encode_stream(model, request::request(self, Inputs::TEXT, &probe)?)
            .map(drop)
    }
}
