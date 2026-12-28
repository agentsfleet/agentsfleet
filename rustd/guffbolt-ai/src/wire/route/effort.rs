//! Explicit opt-in for a Chat gateway with an effort field.

use super::{Api, Route};
use crate::error::{ErrorKind, Result};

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
}
