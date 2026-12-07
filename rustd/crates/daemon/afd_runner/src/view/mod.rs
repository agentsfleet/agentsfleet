//! Operator-plane runner list, detail, and history reads.
//!
//! A page size reaching these reads is a plain row count: the operator plane
//! proves every runner `?limit` inside `af_core::paging::CEILING` through
//! `af_validate::Limit` before it calls one.

mod decode;
mod history;
mod page_row;
mod store;

use af_core::id::Uuid7;
use af_wire::runner::{
    AssignedPolicy, CapabilityReport, HostFacts, RunnerLiveness, SelftestReport,
};
use afd_api_wire::admin::RunnerEventItem;
use jiff::Timestamp;

pub use self::history::RunnerHistoryFilter;

/// The final composite key from a page, used to seek the next one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeysetCursor {
    created_at: Timestamp,
    id: Uuid7,
    event_type: Option<String>,
}

impl KeysetCursor {
    /// A cursor from a row the service already decoded.
    #[must_use]
    pub const fn new(created_at: Timestamp, id: Uuid7) -> Self {
        Self {
            created_at,
            id,
            event_type: None,
        }
    }

    /// A history cursor carrying the event-type tie-breaker for same-millisecond
    /// run acquisition and release rows that share one `(created_at, id)`.
    #[must_use]
    pub const fn for_event(created_at: Timestamp, id: Uuid7, event_type: String) -> Self {
        Self {
            created_at,
            id,
            event_type: Some(event_type),
        }
    }

    /// The instant half of the database boundary.
    #[must_use]
    pub const fn created_at(&self) -> Timestamp {
        self.created_at
    }

    /// The identifier half of the database boundary.
    #[must_use]
    pub const fn id(&self) -> &Uuid7 {
        &self.id
    }

    /// The event-type tie-breaker, present on history page cursors.
    #[must_use]
    pub fn event_type(&self) -> Option<&str> {
        self.event_type.as_deref()
    }
}

/// One operator list row. Authentication material is unrepresentable here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerItem {
    cordon: Option<afd_api_wire::operator::RunnerCordon>,
    /// Canonical runner identifier.
    id: Uuid7,
    /// The tenant that registered this runner; `None` for a platform runner.
    tenant_id: Option<Uuid7>,
    /// Stable host identity supplied at enrolment.
    host_id: String,
    /// Assigned isolation tier spelling.
    sandbox_tier: String,
    /// Operator-controlled status.
    status: afd_api_wire::admin::AdminState,
    /// Runtime state derived from heartbeat and run rows.
    liveness: RunnerLiveness,
    /// Placement labels, as enrolment or the last operator replacement stored them.
    labels: Vec<String>,
    /// Last heartbeat, or [`crate::sql::NEVER_SEEN`] when it has never connected.
    last_seen_at: Timestamp,
    /// Enrolment instant.
    created_at: Timestamp,
    /// Policy currently assigned to the host.
    assigned_policy: AssignedPolicy<'static>,
    /// Capability report most recently supplied by the host.
    achievable: Option<CapabilityReport<'static>>,
    /// Whether the assigned policy exceeds the reported capability.
    degraded: bool,
    /// Stored explanation for a degraded verdict.
    degraded_reason: Option<String>,
    /// The host's processors, memory and free sandbox disk, as beats last read them.
    host: HostFacts,
}

impl RunnerItem {
    /// Automatic quarantine, independent of the operator's status.
    #[must_use]
    pub const fn cordon(&self) -> Option<&afd_api_wire::operator::RunnerCordon> {
        self.cordon.as_ref()
    }

    /// Canonical runner identifier.
    #[must_use]
    pub const fn id(&self) -> &Uuid7 {
        &self.id
    }

    /// The tenant that registered this runner; `None` for a platform runner.
    #[must_use]
    pub const fn tenant_id(&self) -> Option<&Uuid7> {
        self.tenant_id.as_ref()
    }

    /// Stable host identity supplied at enrolment.
    #[must_use]
    pub fn host_id(&self) -> &str {
        &self.host_id
    }

    /// Assigned isolation tier spelling.
    #[must_use]
    pub fn sandbox_tier(&self) -> &str {
        &self.sandbox_tier
    }

    /// Operator-controlled status.
    #[must_use]
    pub const fn status(&self) -> afd_api_wire::admin::AdminState {
        self.status
    }

    /// Runtime state derived from heartbeat and run rows.
    #[must_use]
    pub const fn liveness(&self) -> RunnerLiveness {
        self.liveness
    }

    /// Placement labels, as enrolment or the last operator replacement stored them.
    #[must_use]
    pub fn labels(&self) -> &[String] {
        &self.labels
    }

    /// Last heartbeat, or [`crate::sql::NEVER_SEEN`] when it has never connected.
    #[must_use]
    pub const fn last_seen_at(&self) -> Timestamp {
        self.last_seen_at
    }

    /// Enrolment instant.
    #[must_use]
    pub const fn created_at(&self) -> Timestamp {
        self.created_at
    }

    /// Policy currently assigned to the host.
    #[must_use]
    pub const fn assigned_policy(&self) -> &AssignedPolicy<'static> {
        &self.assigned_policy
    }

    /// Capability report most recently supplied by the host.
    #[must_use]
    pub const fn achievable(&self) -> Option<&CapabilityReport<'static>> {
        self.achievable.as_ref()
    }

    /// Whether the assigned policy exceeds the reported capability.
    #[must_use]
    pub const fn is_degraded(&self) -> bool {
        self.degraded
    }

    /// Stored explanation for a degraded verdict.
    #[must_use]
    pub fn degraded_reason(&self) -> Option<&str> {
        self.degraded_reason.as_deref()
    }

    /// The host's processors, memory and free sandbox disk, as beats last read them.
    #[must_use]
    pub const fn host(&self) -> HostFacts {
        self.host
    }
}

/// A keyset page of runners.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerPage {
    /// Rows in newest-first keyset order.
    items: Vec<RunnerItem>,
    /// Total runners independent of this page boundary.
    total: i64,
    /// Boundary for the next page, absent when this page is short.
    next_cursor: Option<KeysetCursor>,
}

impl RunnerPage {
    /// Rows in newest-first keyset order.
    #[must_use]
    pub fn items(&self) -> &[RunnerItem] {
        &self.items
    }

    /// Consumes the page and returns its rows.
    #[must_use]
    pub fn into_items(self) -> Vec<RunnerItem> {
        self.items
    }

    /// Total runners independent of this page boundary.
    #[must_use]
    pub const fn total(&self) -> i64 {
        self.total
    }

    /// Boundary for the next page.
    #[must_use]
    pub const fn next_cursor(&self) -> Option<&KeysetCursor> {
        self.next_cursor.as_ref()
    }
}

/// The single-runner read with its live counters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerDetail {
    /// The same runner shape the list returns.
    item: RunnerItem,
    /// Live runs currently held by this runner.
    active_run_count: i64,
    /// Distinct fleets represented by those live runs.
    active_fleet_count: i64,
    /// Outstanding self-test request instant.
    selftest_requested_at: Option<Timestamp>,
    /// Most recent self-test completion instant.
    selftest_completed_at: Option<Timestamp>,
    /// Most recent complete self-test report.
    selftest: Option<SelftestReport<'static>>,
    /// Continuous healthy heartbeats required before automatic quarantine lifts.
    healthy_before_uncordon_seconds: u64,
}

impl RunnerDetail {
    /// The same runner shape the list returns.
    #[must_use]
    pub const fn item(&self) -> &RunnerItem {
        &self.item
    }

    /// Live runs currently held by this runner.
    #[must_use]
    pub const fn active_run_count(&self) -> i64 {
        self.active_run_count
    }

    /// Distinct fleets represented by those live runs.
    #[must_use]
    pub const fn active_fleet_count(&self) -> i64 {
        self.active_fleet_count
    }

    /// Outstanding self-test request instant.
    #[must_use]
    pub const fn selftest_requested_at(&self) -> Option<Timestamp> {
        self.selftest_requested_at
    }

    /// Most recent self-test completion instant.
    #[must_use]
    pub const fn selftest_completed_at(&self) -> Option<Timestamp> {
        self.selftest_completed_at
    }

    /// Most recent complete self-test report.
    #[must_use]
    pub const fn selftest(&self) -> Option<&SelftestReport<'static>> {
        self.selftest.as_ref()
    }

    /// Continuous healthy heartbeats required before automatic quarantine lifts.
    #[must_use]
    pub const fn healthy_before_uncordon_seconds(&self) -> u64 {
        self.healthy_before_uncordon_seconds
    }
}

/// A keyset page of append-only runner history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerHistoryPage {
    /// History rows in newest-first keyset order.
    items: Vec<RunnerEventItem<'static>>,
    /// Total history rows for this runner.
    total: i64,
    /// Boundary for the next page, absent when this page is short.
    next_cursor: Option<KeysetCursor>,
}

impl RunnerHistoryPage {
    /// History rows in newest-first keyset order.
    #[must_use]
    pub fn items(&self) -> &[RunnerEventItem<'static>] {
        &self.items
    }

    /// Consumes the page and returns its history rows.
    #[must_use]
    pub fn into_items(self) -> Vec<RunnerEventItem<'static>> {
        self.items
    }

    /// Total history rows for this runner.
    #[must_use]
    pub const fn total(&self) -> i64 {
        self.total
    }

    /// Boundary for the next page.
    #[must_use]
    pub const fn next_cursor(&self) -> Option<&KeysetCursor> {
        self.next_cursor.as_ref()
    }
}

#[cfg(test)]
mod tests;
