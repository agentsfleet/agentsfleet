//! Measured usage accumulates across every run that resumes the task.

use serde::{Deserialize, Serialize};

/// Measured usage retained on the objective, including stopped attempts.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DurableTaskUsage {
    /// Measured paid-model cost, including coding and decision calls.
    #[serde(with = "crate::nanos")]
    #[cfg_attr(feature = "openapi", schema(value_type = crate::nanos::Decimal))]
    pub model_nanos: i64,
    // A decimal string: an uncapped task passes 2^53 nanoseconds (about 104
    // days), past which a JSON number loses precision in JavaScript readers.
    /// Cumulative measured running time, in nanoseconds.
    #[serde(with = "crate::nanos")]
    #[cfg_attr(feature = "openapi", schema(value_type = crate::nanos::Decimal))]
    pub running_nanos: i64,
    /// Distinct issued runs.
    pub runs: u32,
    /// Physical publication attempts.
    pub publications: u32,
    /// Physical decision calls, including retries.
    pub decision_calls: u32,
}
