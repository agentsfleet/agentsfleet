//! What a gate's own failure decides, as data rather than as control flow.
//!
//! # Named for the fault, not for the posture
//!
//! `Posture` is already taken, and by the money path: [`afd_billing::Posture`]
//! is who supplies the provider key, which is the spelling
//! `billing.usage_events.posture` uses and therefore the one that keeps its
//! name. A module called `posture` beside it meant [`super`] imported
//! `posture::PAYER` and `Posture` on adjacent lines for two unrelated
//! questions — who pays, and what a dead datastore means.
//!
//! `balanceCoversEstimate` contains three separate `catch return true` — on the
//! acquire, on the wallet load, and on the rate lookup. Each is a fail-open
//! decision a reviewer has to notice individually, and a fourth statement added
//! later inherits nothing from the three above it.
//!
//! Here the posture is a field on a [`Gate`] value, declared beside the gate's
//! name, and [`Gate::absorb`] is the only code that acts on it. Adding a gate
//! means stating a posture; changing a posture means editing one line that
//! reads like the sentence it enforces.

use af_core::error_code::{self, Coded, Logged};

use crate::run::start_check::{Declined, Transient};

/// What a gate's own failure decides.
///
/// A DATASTORE fault never ends an event permanently. Permanence comes from
/// verdicts — an exhausted or missing wallet, a workspace naming no tenant —
/// and those arrive as `Ok`, not as `Err`. That split is RULE ECL held at the
/// type level rather than in a comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OnFault {
    /// Answer no-work. The delivery stays leasable and the next poll retries.
    Retry,
}

/// One gate, and what its failure means.
#[derive(Debug, Clone, Copy)]
pub(super) struct Gate {
    /// The `event` a fault at this gate logs under.
    pub(super) event: &'static str,
    /// What a fault here decides.
    pub(super) on_fault: OnFault,
}

/// The tenant's credit pool. Fails CLOSED on database outage.
pub(super) const BALANCE: Gate = Gate {
    event: "run_balance_unavailable",
    on_fault: OnFault::Retry,
};

/// Resolving who pays. Fails to RETRY.
pub(super) const PAYER: Gate = Gate {
    event: "run_tenant_lookup_failed",
    on_fault: OnFault::Retry,
};

impl Gate {
    /// Apply this gate's declared posture to a fault, logging it once.
    ///
    /// `None` means the pass continues — which for [`OnFault::Start`] IS the
    /// fail-open decision, taken here rather than by a `catch` returning a bare
    /// `true` eight frames down.
    ///
    /// A caller at a [`OnFault::Retry`] gate knows this answers `Some` and
    /// spells that `absorb(&fault).ok_or(fault)`: one expression, and if the
    /// posture is ever changed to `Start` the gate propagates the error instead
    /// of silently starting — which is the right way for that edit to fail.
    #[expect(
        clippy::unnecessary_wraps,
        reason = "retains Option<Declined> return shape so future OnFault variants remain checked"
    )]
    pub(super) fn absorb(self, fault: &impl Coded) -> Option<Declined> {
        // Hoisted: the `log` bridge duplicates field expressions and llvm-cov
        // scores the dead copy.
        let code = error_code::INTERNAL_DB_QUERY.as_str();
        let Logged {
            error_code: cause_error_code,
            reason,
        } = fault.logged();
        let event = self.event;
        match self.on_fault {
            OnFault::Retry => {
                {
                    let (error_code, message) = (
                        &code,
                        format_args!(
                            "the pass ended early; the delivery stays leasable and the next poll retries"
                        ),
                    );
                    tracing::warn!(message, error_code, cause_error_code, event, reason);
                };
                Some(Declined::Retry(Transient { at: event }))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::BALANCE;
    use crate::run::start_check::{Declined, Transient};

    /// A billing failure to absorb.
    ///
    /// Which kind is immaterial — `absorb` reads the posture beside the gate's
    /// name, never the fault. Built by LIFTING a datastore refusal, which is
    /// total: the billing kinds are private to their crate, and a sample picked
    /// out of a list would need an arm for the list being empty.
    fn fault() -> afd_billing::Error {
        afd_db::error::missing_url(afd_db::DbRole::Default).into()
    }

    /// A fail-closed balance gate absorbs its fault into a retry rather than
    /// admitting an unfunded run during a datastore outage.
    #[test]
    fn a_money_gate_fails_closed_into_retry() {
        assert_eq!(
            BALANCE.absorb(&fault()),
            Some(Declined::Retry(Transient { at: BALANCE.event }))
        );
    }
}
