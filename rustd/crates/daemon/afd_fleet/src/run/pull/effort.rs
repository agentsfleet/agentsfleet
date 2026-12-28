//! Validate the model's effective effort before issuing work or opening a hold.

use af_core::{id::Uuid7, turn::label};
use af_wire::reasoning::{self, Effort};
use afd_credential::provider::Resolved;

use super::{RunService, Step};
use crate::error::Result;
use crate::run::{envelope::Acquired, installed::Installed};

impl RunService {
    /// An unsupported setting ends the turn without making a model call.
    pub(super) async fn resolve_effort(
        &self,
        acquired: &Acquired,
        installed: &Installed,
        model_ref: &str,
        resolved: &Resolved,
        runner_id: &Uuid7,
    ) -> Result<Step<Option<Effort>>> {
        let own = if model_ref == installed.model_ref {
            installed.reasoning_effort
        } else {
            None
        };
        let Some(level) = own.or(resolved.configured_effort) else {
            return Ok(Step::Go(None));
        };
        let options = resolved.inference.as_ref().and_then(|settings| {
            reasoning::options(&resolved.provider, &resolved.model, settings, None)
        });
        if options.is_some_and(|options| options.levels.contains(&level)) {
            return Ok(Step::Go(Some(level)));
        }
        let label = if own.is_some() {
            label::FLEET_EFFORT_UNAVAILABLE
        } else {
            label::PLATFORM_EFFORT_UNAVAILABLE
        };
        self.refused(acquired, label, runner_id, level.as_str())
            .await?;
        Ok(Step::Stop)
    }
}
