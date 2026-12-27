//! The two answers a check that did not start the run can give.
//!
//! Split from [`StartCheck`] because a caller acting on a stop has two arms
//! to act on, not three: a type that also carried `Start` made every stop
//! handler carry an arm for a pass that had already let the event through.

use super::{Billed, Refusal, StartCheck, Transient};

/// Why a check stopped short of starting the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Declined {
    /// End the event with this label.
    Refuse(Refusal),
    /// Leave the delivery leasable; the next poll tries again.
    Retry(Transient),
}

impl StartCheck {
    /// The billing a start carries, or the stop it declined with.
    ///
    /// # Errors
    /// Every arm but [`StartCheck::Start`], as its [`Declined`] twin.
    pub fn started(self) -> Result<Billed, Declined> {
        match self {
            Self::Start(billed) => Ok(billed),
            Self::Refuse(refusal) => Err(Declined::Refuse(refusal)),
            Self::Retry(transient) => Err(Declined::Retry(transient)),
        }
    }
}

impl From<Declined> for StartCheck {
    fn from(declined: Declined) -> Self {
        match declined {
            Declined::Refuse(refusal) => Self::Refuse(refusal),
            Declined::Retry(transient) => Self::Retry(transient),
        }
    }
}
