//! Physical context and output space are planned before a provider send.

use crate::{RETAIN_RECENT_GROUPS, Result, SUMMARY_OUTPUT_TOKENS, error::ErrorKind};

/// Default compaction fill, in integer percent of the selected physical window.
pub const COMPACT_PERCENT: u32 = 90;
/// Space available to input and reserved output after framing headroom.
pub const SAFE_PERCENT: u32 = 95;
const PERCENT: u64 = 100;

/// The selected physical window and the output that the next call may spend.
#[derive(Debug, Clone, Copy)]
pub struct Window {
    tokens: u32,
    output: u32,
    trigger: u32,
    safe: u32,
    operating: u32,
    retain_recent_groups: usize,
    summary_output_tokens: u32,
}

impl Window {
    /// Uses the physical model window and a finite remaining output allowance.
    ///
    /// # Errors
    /// A zero window or output allowance cannot authorize a model call.
    pub fn new(tokens: u32, output: u32) -> Result<Self> {
        if tokens == 0 || output == 0 {
            return Err(ErrorKind::Window.into());
        }
        Ok(Self {
            tokens,
            output,
            trigger: COMPACT_PERCENT,
            safe: SAFE_PERCENT,
            operating: tokens,
            retain_recent_groups: RETAIN_RECENT_GROUPS,
            summary_output_tokens: SUMMARY_OUTPUT_TOKENS,
        })
    }

    /// An authored operating threshold may request earlier compaction.
    #[must_use]
    pub fn with_trigger_percent(self, percent: u32) -> Self {
        Self {
            trigger: percent.clamp(1, COMPACT_PERCENT),
            ..self
        }
    }

    /// Overrides the safe physical window fraction, in integer percent.
    #[must_use]
    pub fn with_safe_percent(self, percent: u32) -> Self {
        Self {
            safe: percent.clamp(1, 100),
            ..self
        }
    }

    /// Overrides how many trailing source groups stay uncompacted when the
    /// source is exhausted.
    #[must_use]
    pub const fn with_retain_recent_groups(self, count: usize) -> Self {
        Self {
            retain_recent_groups: count,
            ..self
        }
    }

    /// Overrides the maximum output tokens requested for compaction summaries.
    #[must_use]
    pub fn with_summary_output_tokens(self, tokens: u32) -> Self {
        Self {
            summary_output_tokens: tokens.max(1),
            ..self
        }
    }

    /// An authored operating budget triggers earlier summaries while summary calls
    /// can still use the selected model's physical headroom.
    #[must_use]
    pub fn with_operating_tokens(self, tokens: u32) -> Self {
        Self {
            operating: if tokens == 0 {
                self.tokens
            } else {
                self.tokens.min(tokens)
            },
            ..self
        }
    }

    /// Physical input ceiling with framing headroom, independent of billing.
    #[must_use]
    pub fn safe_tokens(self) -> u64 {
        (u64::from(self.tokens) * u64::from(self.safe)).div_euclid(PERCENT)
    }

    /// Trailing complete groups retained verbatim during compaction.
    #[must_use]
    pub const fn retain_recent_groups(self) -> usize {
        self.retain_recent_groups
    }

    /// Compaction summary output token ceiling before host output clipping.
    #[must_use]
    pub const fn summary_output_tokens(self) -> u32 {
        self.summary_output_tokens
    }

    /// The host's finite remaining output allowance.
    #[must_use]
    pub const fn output_tokens(self) -> u32 {
        self.output
    }

    /// Input fill at which the host requests compaction.
    #[must_use]
    pub fn trigger_tokens(self) -> u64 {
        (u64::from(self.operating) * u64::from(self.trigger)).div_euclid(PERCENT)
    }

    /// Whether the next complete input requires summarization first.
    #[must_use]
    pub fn needs_compaction(self, input: u64) -> bool {
        input >= self.trigger_tokens()
            || input.saturating_add(u64::from(self.output)) > self.safe_tokens()
    }

    /// The finite output that fits after this complete input.
    ///
    /// # Errors
    /// Pinned input exhausted the usable physical window.
    pub fn fit_output(self, input: u64) -> Result<u32> {
        let remaining = self.safe_tokens().saturating_sub(input);
        let output = u64::from(self.output).min(remaining);
        u32::try_from(output)
            .ok()
            .filter(|value| *value > 0)
            .ok_or_else(|| ErrorKind::Window.into())
    }
}
