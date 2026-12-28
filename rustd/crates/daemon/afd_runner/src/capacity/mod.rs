//! Serializes fleet runs on the physical host's assigned limit.
//!
//! Callers retain the transaction through the guarded run write. The census
//! is a separate statement after the host lock: a statement snapshot acquired
//! before waiting for that lock could miss the preceding assignment's commit.

use af_core::id::Uuid7;
use jiff::Timestamp;
use sqlx::{Postgres, Transaction};

use crate::error::{Result, query};

pub mod authority;
pub mod choice;
mod guard;
pub use guard::{Guard, proof};
mod sql;

/// Which work the census is read for, and so which idle parks it reports;
/// this never grants connection authority.
#[derive(Debug, Clone, Copy)]
pub enum Work<'a> {
    /// New work for this fleet: the census reports every other fleet's park.
    Fleet(&'a Uuid7),
    /// Current work renewing its live run: the census reports no park.
    Existing,
}

/// Whether a locked host may take the work it was locked for, and whether a
/// tenant owns it, as the host lock's statement answered both.
#[derive(Debug, Clone, Copy, sqlx::FromRow)]
struct Ownership {
    serves: bool,
    tenant_owned: bool,
}

/// Capacity observed while holding the host row until transaction completion.
#[derive(Debug, Clone, Copy)]
pub struct Capacity {
    now: Timestamp,
    workers: i32,
    occupied: i64,
    parked: i64,
    assignments_allowed: bool,
    renewals_allowed: bool,
    run_version: i64,
}

impl Capacity {
    /// Authoritative database time, read once the host lock was held.
    #[must_use]
    pub const fn now(self) -> Timestamp {
        self.now
    }

    /// Whether one additional run fits the currently assigned worker limit.
    ///
    /// Live runs alone fill a worker, as in the fleet issue's census
    /// (`afd_fleet`'s `insert_run_with_turn.sql`): an idle park takes none.
    #[must_use]
    pub fn can_assign(self) -> bool {
        self.assignments_allowed && self.occupied < i64::from(self.workers)
    }

    /// Live runs on the host.
    #[must_use]
    pub const fn occupied(self) -> i64 {
        self.occupied
    }

    /// Idle parks on the host the census was asked to report ([`Work`]).
    #[must_use]
    pub const fn parked(self) -> i64 {
        self.parked
    }

    /// The host's assigned worker limit.
    #[must_use]
    pub const fn workers(self) -> i32 {
        self.workers
    }

    /// A renewal retains an already counted, unexpired run.
    #[must_use]
    pub fn can_renew(self) -> bool {
        self.renewals_allowed && self.occupied <= i64::from(self.workers)
    }
}

/// [`sql::LOCK_HOST`]'s row.
#[derive(Debug, sqlx::FromRow)]
struct Host {
    authorized: bool,
    worker_count: i32,
    status: String,
    degraded: bool,
    cordon_reason: Option<String>,
    run_version: i64,
    decision_selected: bool,
    #[sqlx(flatten)]
    ownership: Ownership,
}

/// [`sql::CENSUS`]'s row.
#[derive(Debug, sqlx::FromRow)]
struct Census {
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    checked_at: Timestamp,
    occupied: i64,
    parked: i64,
}

/// Nullable projection of a `FOR UPDATE` host lock joined off an enclosing
/// parent-lock CTE (`LEFT JOIN host ON true`).
///
/// Decoding through this row type and [`Self::into_held`] keeps host
/// authorization and assignment-eligibility rules in one place across
/// [`lock_host`] and callers that fold the host lock into a parent-lock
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

/// The host row as [`lock_host`] holds it: what the assignment checks before the
/// guarded run insert counts the host's census itself.
#[derive(Debug, Clone, Copy)]
pub struct Held {
    assignments_allowed: bool,
    run_version: i64,
    decision_selected: bool,
    ownership: Ownership,
}

impl Held {
    fn from_parts(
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

fn assignments_allowed(status: &str, degraded: bool, cordon_reason: Option<&str>) -> bool {
    !degraded && cordon_reason.is_none() && status == crate::sql::RUNNER_STATUS_ACTIVE
}

/// Lock the host row and prove its owner, without the census.
///
/// For the fleet issue, whose insert counts occupied workers in its own guard:
/// that statement's snapshot is taken after this lock, so it sees the
/// preceding assignment's commit as the separate census statement did.
///
/// # Errors
/// Reports a datastore that would not answer.
pub async fn lock_host<'a>(
    transaction: &mut Transaction<'_, Postgres>,
    guard: impl Into<Guard<'a>>,
    work_tenant: Option<&Uuid7>,
) -> Result<Option<Held>> {
    Ok(locked(transaction, guard, work_tenant, sql::LOCK_HOST)
        .await?
        .map(|(_, host)| {
            Held::from_parts(
                &host.status,
                host.degraded,
                host.cordon_reason.as_deref(),
                host.run_version,
                host.decision_selected,
                host.ownership,
            )
        }))
}

/// The authorized host row, under its lock, and the runner it names.
async fn locked<'g>(
    transaction: &mut Transaction<'_, Postgres>,
    guard: impl Into<Guard<'g>>,
    work_tenant: Option<&Uuid7>,
    statement: &'static str,
) -> Result<Option<(Uuid7, Host)>> {
    let guard = guard.into();
    // Named from the guard's kind, never read off a missing digest.
    let connected = matches!(guard, Guard::Connected { .. });
    let (runner_id, digest, connection) = proof(guard);
    let host = sqlx::query_as::<_, Host>(statement)
        .bind(runner_id)
        .bind(digest)
        .bind(connection)
        .bind(work_tenant)
        .bind(connected)
        .fetch_optional(&mut **transaction)
        .await
        .map_err(query(sql::CONTEXT))?;
    Ok(host
        .filter(|host| host.authorized)
        .map(|host| (runner_id.clone(), host)))
}

/// Lock a host and count live work and applicable parks using a fresh snapshot.
///
/// `None` means the authenticated host was removed. Cordoned/draining hosts
/// may finish current work but cannot take more; revoked/degraded hosts do
/// neither. Run-specific original-expiry/fence checks remain mandatory.
///
/// # Errors
/// Preserves statement and column failures with their query context.
pub async fn lock<'a>(
    transaction: &mut Transaction<'_, Postgres>,
    guard: impl Into<Guard<'a>>,
    work: Work<'_>,
    work_tenant: Option<&Uuid7>,
) -> Result<Option<Capacity>> {
    // Renewals share the host row (FOR KEY SHARE) so concurrent heartbeats
    // (FOR NO KEY UPDATE) never block; new assignments take FOR UPDATE.
    let statement = match work {
        Work::Fleet(_) => sql::LOCK_HOST,
        Work::Existing => sql::SHARE_HOST,
    };
    let Some((runner_id, host)) = locked(transaction, guard, work_tenant, statement).await? else {
        return Ok(None);
    };
    let census = sqlx::query_as::<_, Census>(sql::CENSUS)
        .bind(&runner_id)
        .bind(crate::sql::RUN_STATUS_ACTIVE)
        .bind(match work {
            Work::Fleet(fleet) => Some(fleet),
            Work::Existing => None,
        })
        .bind(!matches!(work, Work::Existing))
        .fetch_one(&mut **transaction)
        .await
        .map_err(query(sql::CONTEXT))?;
    Ok(Some(Capacity {
        now: census.checked_at,
        workers: host.worker_count,
        occupied: census.occupied,
        parked: census.parked,
        assignments_allowed: assignments_allowed(
            &host.status,
            host.degraded,
            host.cordon_reason.as_deref(),
        ),
        renewals_allowed: !host.degraded && renewable_state(&host.status),
        run_version: host.run_version,
    }))
}

/// The host states a renewal may run in: one list, read by the locked
/// capacity check and by a host's renewal statement alike.
const RENEWABLE: [afd_api_wire::admin::AdminState; 3] = [
    afd_api_wire::admin::AdminState::Active,
    afd_api_wire::admin::AdminState::Cordoned,
    afd_api_wire::admin::AdminState::Draining,
];

fn renewable_state(state: &str) -> bool {
    af_core::spelling::from_spelling::<afd_api_wire::admin::AdminState>(state)
        .is_some_and(|state| RENEWABLE.contains(&state))
}

/// [`RENEWABLE`]'s states spelled as `runner.runners.status` stores them, for
/// a statement that reads the host without its lock.
#[must_use]
pub fn renewable_states() -> Vec<String> {
    RENEWABLE
        .iter()
        .filter_map(af_core::spelling::to_spelling)
        .collect()
}

/// Why issue refused a placement the assignment should already have filtered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlacementRefusal {
    /// A tenant's runner was assigned another tenant's work.
    ForeignTenant,
    /// A tenant's runner was assigned work that would carry a platform model key.
    PlatformModel,
}

impl PlacementRefusal {
    /// The log's `reason` value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ForeignTenant => "foreign_tenant",
            Self::PlatformModel => "platform_model",
        }
    }
}

/// Logs a refused placement. Any occurrence means the assignment's filter has a hole,
/// so it is an error with its registry code, never a debug line.
pub fn refused_placement(runner: &Uuid7, refusal: PlacementRefusal) {
    let runner_id = runner.as_str();
    let reason = refusal.as_str();
    let error_code = af_core::error_code::RUNNER_PLACEMENT_REFUSED.as_str();
    // Hoisted out of the macro: `tracing`'s `log` feature compiles an event's
    // fields twice, and llvm-cov reports the dead copy.
    let (event, message) = (
        "runner_placement_refused",
        format_args!("issue refused a placement the assignment should have filtered"),
    );
    tracing::error!(message, error_code, runner_id, reason, event);
}

#[cfg(test)]
#[path = "optional_host_tests.rs"]
mod optional_host_tests;
