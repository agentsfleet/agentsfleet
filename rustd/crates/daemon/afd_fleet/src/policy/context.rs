//! How much context a run gets, resolved per run from the fleet's model.
//!
//! A fleet carries no context settings of its own. The saved provider model
//! supplies the window; the rest are fixed defaults.

use af_wire::policy::ContextBudget;

/// How often a run checkpoints its memory when it does not say.
pub const DEFAULT_MEMORY_CHECKPOINT_EVERY: u32 = 5;

/// The fill fraction at which a stage chunks when the fleet does not say.
pub const DEFAULT_STAGE_CHUNK_THRESHOLD: f32 = 0.90;

/// What the tenant's resolved provider offers the budget.
///
/// A named type rather than two loose parameters, because a `(u32, &str)` pair
/// at the call site is two values that compile clean in either order.
#[derive(Debug, Clone, Copy, Default)]
pub struct Overlay<'a> {
    /// The resolved model's context cap, or zero when nothing resolved.
    pub cap_tokens: u32,
    /// The resolved model, or empty when nothing resolved.
    pub model: &'a str,
}

/// The budget this run runs under, from the resolved provider model alone.
#[must_use]
pub fn resolve(overlay: Overlay<'_>) -> ContextBudget<'_> {
    ContextBudget {
        memory_checkpoint_every: DEFAULT_MEMORY_CHECKPOINT_EVERY,
        stage_chunk_threshold: DEFAULT_STAGE_CHUNK_THRESHOLD,
        model: overlay.model.into(),
        context_cap_tokens: overlay.cap_tokens,
    }
}
