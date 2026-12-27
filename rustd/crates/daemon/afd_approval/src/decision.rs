//! What an operator may write into a gate's `status` column.
//!
//! # Three arms, and `pending` is not one of them
//!
//! The runner plane's `Status` has more, because it READS the column and has
//! to recognise every state a row can be in. This type is what a decision
//! WRITES, and "resolve this to still-waiting" is not a decision — so the type
//! cannot express it, and no statement here needs a guard against it. That is
//! the whole reason the operator side does not reuse the reader's enum.
//!
//! The spellings come from [`afd_api_wire::approval::status`], shared with the
//! reader rather than copied: a drift between the two would make a row one
//! plane wrote the other could not read, and the gate would sit pending forever
//! with a human's answer landing nowhere.

use afd_api_wire::approval::status;

/// A terminal answer to an approval gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// A reviewer said yes.
    Approved,
    /// A reviewer said no.
    Denied,
    /// A person answered a run's question; the answer is the gate's detail.
    Answered,
}

impl Decision {
    /// The spelling this decision stores.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Approved => status::APPROVED,
            Self::Denied => status::DENIED,
            Self::Answered => status::ANSWERED,
        }
    }
}
