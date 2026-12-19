//! Reported capability, resolved to the row's verdict.
//!
//! Pure — no clock, no rows, no datastore — so it is a unit test and the
//! heartbeat only orchestrates reads and writes around it.
//!
//! # A host proves itself by reporting
//!
//! One engine builds every sandbox: Firecracker, behind a hardware virtual
//! machine whose own kernel confines files, system calls and processes, whose
//! size caps its resources, and whose network the host holds to the assigned
//! posture. A report can name no other engine or wall, so nothing here
//! compares one with the assignment: a host that has reported is healthy, and
//! one that never has is degraded. The daemon asks a host for no Linux
//! mechanism by name.
//!
//! # A verdict is one value, not two fields that must agree
//!
//! A `bool` beside an optional reason can spell two states that must never
//! exist: degraded with no reason, and not degraded WITH one. Here it is an
//! enum, so [`Verdict::Healthy`] has nowhere to put a reason and
//! [`Verdict::Degraded`] cannot omit one.
//!
//! The reason strings are the operator-facing vocabulary: they land on the
//! runner row verbatim, and an operator greps for them. Change their bytes
//! only on purpose.

use af_wire::runner::{CapabilityReport, Kvm};

/// The host has never reported what it can enforce.
pub const REASON_NO_CAPABILITY_REPORT: &str = "no capability report";
/// The host lacks permission to open `/dev/kvm`.
pub const REASON_KVM_DENIED: &str = "kvm device permission denied";
/// The host has no `/dev/kvm` device.
pub const REASON_KVM_ABSENT: &str = "kvm device absent";

/// Whether a runner may take work, and why not when it may not.
///
/// An enum rather than a `bool` beside an `Option<&str>`, so the two illegal
/// combinations that pair can spell are unrepresentable here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The host has reported what it runs.
    Healthy,
    /// The host has not proved it can take work, and this is why.
    Degraded {
        /// One of this module's `REASON_*` constants. Always `'static`: a
        /// verdict is never row-owned text, so it can be written to a row and
        /// echoed on a heartbeat without a lifetime following it.
        reason: &'static str,
    },
}

impl Verdict {
    /// Whether this verdict bars the runner from taking work.
    #[must_use]
    pub const fn is_degraded(self) -> bool {
        matches!(self, Self::Degraded { .. })
    }

    /// The reason, when there is one.
    ///
    /// The column is nullable and the wire field is optional, so both take this
    /// directly rather than each deciding what a healthy verdict writes.
    #[must_use]
    pub const fn reason(self) -> Option<&'static str> {
        match self {
            Self::Healthy => None,
            Self::Degraded { reason } => Some(reason),
        }
    }

    /// A degraded verdict naming `reason`.
    const fn degraded(reason: &'static str) -> Self {
        Self::Degraded { reason }
    }
}

/// Resolves what the host reported it runs to the row's verdict.
///
/// A host that has never reported has proved nothing, so it is degraded.
#[must_use]
pub const fn reconcile(achievable: Option<&CapabilityReport<'_>>) -> Verdict {
    match achievable {
        None => Verdict::degraded(REASON_NO_CAPABILITY_REPORT),
        Some(report) => match report.kvm {
            Kvm::Usable => Verdict::Healthy,
            Kvm::Denied => Verdict::degraded(REASON_KVM_DENIED),
            Kvm::Absent => Verdict::degraded(REASON_KVM_ABSENT),
        },
    }
}

#[cfg(test)]
#[path = "reconcile_tests.rs"]
mod tests;
