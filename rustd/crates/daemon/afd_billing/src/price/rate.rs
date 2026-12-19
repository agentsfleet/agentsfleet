//! One usage line priced: [`Rater::rate`].

use af_core::id::Uuid7;
use af_wire::usage::UsageLine;
use jiff::Timestamp;

use super::PriceBook;
use crate::error::charge_overflow;
use crate::nanos::{MS_PER_SEC, TOKENS_PER_MTOK};
use crate::{Nanos, Posture, RUN_NANOS_PER_SEC, Result};

/// The span a piece of work ran over, which bounds a line's `at`.
///
/// A runner reports when each request was made; the daemon clamps that to the
/// work's own window before choosing a price, so a reported time can neither
/// backdate a request into a cheaper range nor push it past the work's end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    /// When the work started.
    pub from: Timestamp,
    /// The latest instant a line of this work may claim.
    pub until: Timestamp,
}

impl Window {
    /// `at`, moved inside the window if it falls outside.
    #[must_use]
    pub fn clamp(self, at: Timestamp) -> Timestamp {
        at.clamp(self.from, self.until.max(self.from))
    }
}

/// A usage line with its price: what every biller receives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RatedLine {
    /// The line as reported, with `at` clamped to its work's window.
    pub usage: UsageLine,
    /// The catalogue tier it was priced at; `None` when no tier covered it or
    /// the work is self-managed.
    pub price: Option<Uuid7>,
    /// What the line costs: runtime plus every priced token category.
    pub charged: Nanos,
    /// Tokens in categories the chosen tier leaves unknown, or every token when
    /// no tier covered the request. Visible, never silently free.
    pub unpriced_tokens: u64,
}

/// Prices one piece of work's lines against one model's [`PriceBook`].
#[derive(Debug, Clone, Copy)]
pub struct Rater<'a> {
    book: &'a PriceBook,
    posture: Posture,
    window: Window,
}

impl<'a> Rater<'a> {
    /// A rater for work run under `posture` inside `window`.
    #[must_use]
    pub const fn new(book: &'a PriceBook, posture: Posture, window: Window) -> Self {
        Self {
            book,
            posture,
            window,
        }
    }

    /// `line`, priced.
    ///
    /// Runtime is charged under both postures; tokens only on the platform's
    /// key. The tier is chosen by the request's whole prompt and its clamped
    /// time. Every category rounds UP to a whole nano on its own, so the
    /// platform never under-bills and over-bills by at most one nano per
    /// category per line (Indy, 2026-10-19).
    ///
    /// # Errors
    /// A charge that does not fit in a signed 64-bit nano count.
    pub fn rate(&self, line: &UsageLine) -> Result<RatedLine> {
        let mut usage = *line;
        usage.at = self.window.clamp(line.at);
        let run_rate = u128::try_from(RUN_NANOS_PER_SEC).map_err(|_neg| charge_overflow())?;
        let ms_per_sec = u128::try_from(MS_PER_SEC).map_err(|_neg| charge_overflow())?;
        let runtime = (u128::from(usage.runtime_ms) * run_rate).div_ceil(ms_per_sec);

        let (price, tokens, unpriced_tokens) = match self.posture {
            Posture::SelfManaged => (None, 0_u128, 0),
            Posture::Platform => match self.book.quote(usage.at, usage.whole_prompt()) {
                None => (None, 0_u128, tokens_of(&usage)),
                Some(tier) => {
                    let (cost, unpriced) = token_cost(&usage, &tier.price)?;
                    (Some(tier.id.clone()), cost, unpriced)
                }
            },
        };

        let total = runtime.checked_add(tokens).ok_or_else(charge_overflow)?;
        let charged = i64::try_from(total).map_err(|_overflow| charge_overflow())?;
        Ok(RatedLine {
            usage,
            price,
            charged: Nanos::from_i64(charged),
            unpriced_tokens,
        })
    }
}

/// Every token a line reports, in any category.
fn tokens_of(usage: &UsageLine) -> u64 {
    usage.whole_prompt() + u64::from(usage.output_tokens)
}

/// The token cost of `usage` at `price`, and the tokens left unpriced.
///
/// `u128` throughout: a `u32` count times a non-negative 64-bit rate cannot
/// overflow it; negative rates are rejected here and the final narrowing
/// happens in [`Rater::rate`].
fn token_cost(usage: &UsageLine, price: &af_core::catalogue::Price) -> Result<(u128, u64)> {
    let tokens_per_mtok = u128::try_from(TOKENS_PER_MTOK).map_err(|_neg| charge_overflow())?;
    let categories = [
        (usage.input_tokens, Some(price.input_nanos_per_mtok)),
        (
            usage.cached_input_tokens,
            Some(price.cached_input_nanos_per_mtok),
        ),
        (usage.cache_write_tokens, price.cache_write_nanos_per_mtok),
        (
            usage.cache_write_5m_tokens,
            price.cache_write_5m_nanos_per_mtok,
        ),
        (
            usage.cache_write_1h_tokens,
            price.cache_write_1h_nanos_per_mtok,
        ),
        (usage.output_tokens, Some(price.output_nanos_per_mtok)),
    ];
    let mut cost = 0_u128;
    let mut unpriced = 0_u64;
    for (tokens, rate) in categories {
        match rate {
            None => unpriced += u64::from(tokens),
            Some(rate) => {
                let rate = u128::try_from(rate).map_err(|_neg| charge_overflow())?;
                cost = cost
                    .checked_add((u128::from(tokens) * rate).div_ceil(tokens_per_mtok))
                    .ok_or_else(charge_overflow)?;
            }
        }
    }
    Ok((cost, unpriced))
}
