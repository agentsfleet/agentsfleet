//! Locked host eligibility projections shared by [`super::lock_host`] and enclosing parent locks.

use super::{Ownership, assignments_allowed};

/// Nullable projection of a `FOR UPDATE` host lock joined off an enclosing
/// parent-lock CTE (`LEFT JOIN host ON true`).
///
/// Decoding through this row type and [`Self::into_held`] keeps host
/// authorization and assignment-eligibility rules in one place across
/// [`super::lock_host`] and callers that fold the host lock into a parent-lock
/// statement.
#[derive(Debug, sqlx::FromRow)]
pub struct OptionalHost {
    status: Option<String>,
    cordon_reason: Option<String>,
    degraded: Option<bool>,
    run_version: Option<i64>,
    decision_selected: Option<bool>,
    serves: Option<bool>,
    tenant_owned: Option<bool>,
    authorized: Option<bool>,
}

impl OptionalHost {
    /// Converts a `LEFT JOIN` host projection into [`Held`], returning `None`
    /// when no host row matched or the stream credential/connection proof
    /// failed (`authorized == false`).
    #[must_use]
    pub fn into_held(self) -> Option<Held> {
        let (
            Some(status),
            Some(degraded),
            Some(run_version),
            Some(decision_selected),
            Some(serves),
            Some(tenant_owned),
            Some(true),
        ) = (
            self.status,
            self.degraded,
            self.run_version,
            self.decision_selected,
            self.serves,
            self.tenant_owned,
            self.authorized,
        )
        else {
            return None;
        };
        Some(Held::from_parts(
            &status,
            degraded,
            self.cordon_reason.as_deref(),
            run_version,
            decision_selected,
            Ownership {
                serves,
                tenant_owned,
            },
        ))
    }
}

/// The host row as [`super::lock_host`] holds it: what the assignment checks
/// before the guarded run insert counts the host's census itself.
#[derive(Debug, Clone, Copy)]
pub struct Held {
    assignments_allowed: bool,
    run_version: i64,
    decision_selected: bool,
    ownership: Ownership,
}

impl Held {
    pub(super) fn from_parts(
        status: &str,
        degraded: bool,
        cordon_reason: Option<&str>,
        run_version: i64,
        decision_selected: bool,
        ownership: Ownership,
    ) -> Self {
        Self {
            assignments_allowed: assignments_allowed(status, degraded, cordon_reason),
            run_version,
            decision_selected,
            ownership,
        }
    }

    /// Whether this host may take the tenant it was locked for: the platform's
    /// hosts take any tenant's work, a tenant's host only its own. Postgres
    /// answers it under the lock, with the predicate the assignment uses.
    #[must_use]
    pub const fn serves(self) -> bool {
        self.ownership.serves
    }

    /// Whether a tenant registered this host, so no platform model key may reach it.
    #[must_use]
    pub const fn tenant_owned(self) -> bool {
        self.ownership.tenant_owned
    }

    /// Whether the host may take new work: active and not degraded. Whether a
    /// worker is free is the insert's to count.
    #[must_use]
    pub const fn can_assign(self) -> bool {
        self.assignments_allowed
    }

    /// The placement choice's revision, which the insert advances.
    #[must_use]
    pub const fn run_version(self) -> i64 {
        self.run_version
    }

    /// Whether the host has a decision profile selected.
    #[must_use]
    pub const fn decision_selected(self) -> bool {
        self.decision_selected
    }
}

#[cfg(test)]
#[path = "optional_host_tests.rs"]
mod optional_host_tests;
