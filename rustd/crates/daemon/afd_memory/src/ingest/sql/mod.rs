//! Statements for `memory.ingest_jobs`.

/// `$1` id, `$2` `fleet_id`, `$3` `workspace_id`, `$4` `turn_id`, `$5` `payload_json`, `$6` now.
pub(crate) const ENQUEUE: &str = include_str!("enqueue.sql");

/// `$1` now, `$2` `stale_claim_cutoff`, `$3` limit.
pub(crate) const CLAIM: &str = include_str!("claim.sql");

/// Holds this job's unchanged claim until its facts commit.
///
/// `$1` id, `$2` claim instant, `$3` fleet, `$4` workspace.
pub(crate) const LOCK_CLAIM: &str = include_str!("lock_claim.sql");

/// True for a saved turn, false if requeued, no row if the claim was lost.
///
/// `$1` id, `$2` claim instant, `$3` now.
pub(crate) const COMPLETE: &str = include_str!("complete.sql");

/// `$1` id, `$2` claim instant, `$3` now, `$4` `last_error`, `$5` `next_attempt_at`.
pub(crate) const RETRY: &str = include_str!("retry.sql");

/// Puts a job back without spending an attempt.
///
/// `$1` id, `$2` claim instant, `$3` now, `$4` `last_error`, `$5` `next_attempt_at`.
pub(crate) const POSTPONE: &str = include_str!("postpone.sql");

/// Releases an unused claim on worker shutdown without modifying `last_error`
/// or `attempt_count`.
///
/// `$1` id, `$2` claim instant, `$3` now.
pub(crate) const RELEASE_CLAIM: &str = include_str!("release_claim.sql");

/// `$1` id, `$2` claim instant, `$3` now, `$4` `last_error`.
pub(crate) const ABANDON: &str = include_str!("abandon.sql");

/// Tells the turns still to be saved what was forgotten since they settled.
///
/// `$1` `fleet_id`, `$2` `workspace_id`, `$3` before when they settled, `$4` texts.
pub(crate) const TELL_FORGOTTEN: &str = include_str!("tell_forgotten.sql");

/// How many unfinished jobs last failed.
pub(crate) const UNSAVED: &str = include_str!("unsaved.sql");

/// `$1` claim hold seconds, `$2` now; returns seconds until earliest due job
/// (or `NULL` when idle) together with the count of unfinished failed jobs.
pub(crate) const NEXT_DUE: &str = include_str!("next_due.sql");
