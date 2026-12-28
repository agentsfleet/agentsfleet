//! Choices carry the runtime eligibility a model's saved facts allow.

use crate::catalogue::{ModelEligibility, ModelPricing, ModelPurpose, WorkspaceModel};
use crate::provider::ModelFacts;

/// [`super::sql::PAGE`]'s row, by column name.
#[derive(sqlx::FromRow)]
pub(super) struct Row {
    pub(super) reference: String,
    is_default: bool,
    provider: String,
    model: String,
    display_name: String,
    inference: Option<sqlx::types::Json<af_wire::inference::ModelInference>>,
    base_url: Option<String>,
    reasoning_effort: Option<sqlx::types::Json<af_wire::reasoning::Effort>>,
    has_key: bool,
    context: i32,
    input: i64,
    output: i64,
}

pub(super) fn eligible(row: Row, purpose: Option<ModelPurpose>) -> Option<WorkspaceModel> {
    let eligible = ModelFacts {
        inference: row.inference.as_ref().map(|settings| &settings.0),
        endpoint: row.base_url.as_deref(),
        context_window_tokens: row.context,
        input_nanos_per_million: row.input,
        output_nanos_per_million: row.output,
    }
    .eligibility();
    let runtime = row.has_key && eligible.runtime;
    let allowed = match purpose {
        Some(ModelPurpose::Runtime) => runtime,
        None => true,
    };
    let reasoning = row
        .inference
        .as_ref()
        .filter(|_| runtime)
        .and_then(|settings| {
            let configured = row.reasoning_effort.map(|level| level.0);
            af_wire::reasoning::options(&row.provider, &row.model, &settings.0, configured)
        });
    allowed.then(|| WorkspaceModel {
        reasoning,
        label: row.display_name,
        reference: row.reference,
        is_default: row.is_default,
        provider: row.provider,
        model: row.model,
        context_window_tokens: row.context,
        max_output_tokens: row
            .inference
            .as_ref()
            .map(|settings| i64::from(settings.0.max_output_tokens)),
        eligibility: ModelEligibility { runtime },
        pricing: ModelPricing {
            input_nanos_per_million: row.input.to_string(),
            output_nanos_per_million: row.output.to_string(),
            runtime_nanos_per_second: afd_billing::RUN_NANOS_PER_SEC.to_string(),
        },
    })
}

#[cfg(test)]
mod tests;
