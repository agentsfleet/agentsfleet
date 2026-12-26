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

#[cfg(test)]
mod tests {
    use super::{DEFAULT_MEMORY_CHECKPOINT_EVERY, DEFAULT_STAGE_CHUNK_THRESHOLD, Overlay, resolve};

    #[test]
    fn nothing_resolved_leaves_the_cap_unknown_and_the_defaults_in_place() {
        // The provider-resolution failure path. An unknown cap stays zero — the
        // runner's chunking needs a real one and must stay inert rather than
        // act on a number nobody established.
        let budget = resolve(Overlay::default());

        assert_eq!(budget.context_cap_tokens, 0);
        assert_eq!(budget.model, "");
        assert_eq!(
            budget.memory_checkpoint_every,
            DEFAULT_MEMORY_CHECKPOINT_EVERY
        );
        // The default is copied through untouched, so the bits match exactly.
        assert_eq!(
            budget.stage_chunk_threshold.to_bits(),
            DEFAULT_STAGE_CHUNK_THRESHOLD.to_bits()
        );
    }

    #[test]
    fn the_resolved_model_supplies_the_cap() {
        let budget = resolve(Overlay {
            cap_tokens: 1_000_000,
            model: "accounts/fireworks/models/kimi-k2.6",
        });

        assert_eq!(budget.context_cap_tokens, 1_000_000);
        assert_eq!(budget.model, "accounts/fireworks/models/kimi-k2.6");
    }
}
