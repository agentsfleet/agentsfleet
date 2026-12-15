//! Ledger discovery and fenced transitions. Lock order is thread, turn, run.

/// Single-statement `FOR NO KEY UPDATE SKIP LOCKED` lane claim over `loops.threads`.
pub const CLAIM_READY_LANE: &str = include_str!("run/claim_ready_lane.sql");

/// Eligible fleets and their oldest unsettled turn (recovery and lapsed-lane fallback).
pub const SELECT_CANDIDATES: &str = include_str!("run/select_ledger_candidates.sql");

/// Whether any work waits, and which probed tenant runners have none to take.
pub const SELECT_WAITING_WORK: &str = include_str!("run/select_waiting_work.sql");

/// Assign the thread and its oldest turn, and open the delivery.
///
/// One statement stamps the turn's fence and opens its event in the same
/// update, expires any prior run, reads the active fleet and its session, and
/// returns the fleet's counters. Selecting the head before SKIP LOCKED prevents exposing a later row. The
/// runnable check follows that lock; the caller rolls the thread and turn
/// back together when the head is gone. A fleet that is not active
/// assigns nothing: no fence moves and no row opens.
pub const ASSIGN_HEAD: &str = include_str!("run/assign_turn_head.sql");

/// Lock the current thread before its turn; false means the assignment was superseded.
pub(crate) const LOCK_TURN: &str = include_str!("run/lock_turn.sql");
/// Refusals and terminal redeliveries settle only a row with a durable ending.
pub(crate) const SETTLE_TERMINAL: &str = include_str!("run/settle_terminal.sql");
/// Reap overdue active attempts, meter their tail runtime, and stamp `billed_at`.
pub(crate) const REAP_EXPIRED_RUNS: &str = include_str!("run/reap_expired_runs.sql");
/// Hand a refused report's run, while it still holds its lane, to `reap_expired_runs`.
pub(crate) const ABANDON_REFUSED_RUN: &str = include_str!("run/abandon_refused_run.sql");
/// Earliest expiry among active unsettled attempts eligible for `reap_expired_runs`.
pub(crate) const NEXT_REAP_EXPIRY: &str = include_str!("run/next_reap_expiry.sql");
