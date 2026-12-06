//! The statements the tool-call record verb and settlement run.
//!
//! Each one names `thread.items` (`afd_db/schema/1710`).

/// The run a record post names, if this runner holds it live, locked for
/// the length of the post's transaction: [`super::standing::SELECT_STANDING`]
/// with the row lock.
///
/// Answers the run's own fencing token beside the fleet's live sequence, so
/// the caller can refuse a holder a reassignment has superseded. `LEFT JOIN`, as the
/// memory fence reads it: a run whose fleet has no thread row is fenced by its
/// own token.
///
/// The lock is what makes the check hold until the write commits. A settle
/// (the report statement locks the run) and a reassignment both change this
/// row, so neither can supersede the run between this check and the upsert —
/// and a stale holder cannot write records after the settle that would have
/// deleted them. It also serialises two posts of one run. The lock is on the
/// run rather than the event row: a
/// settle takes the run lock before the tenant's wallet, so it never waits on
/// a post while holding the wallet.
///
/// `$1` run, `$2` runner, `$3` the active status. The deadline is judged
/// after the lock wait, for the reason [`super::standing::RUN_READ`] gives.
pub const SELECT_LIVE_RUN: &str = const_format::concatcp!(
    super::standing::RUN_READ,
    "FOR NO KEY UPDATE OF l",
    super::standing::RUN_JUDGED
);

/// Proves the live run, checks its fence, reads served turns under `FOR SHARE`,
/// and upserts the post's records in one statement.
///
/// The unique key `(run_id, sequence)` is the upsert's arbiter, so a retried
/// post rewrites the rows it already wrote and adds none. A record naming a
/// turn the run does not serve joins no turn and is not written.
pub const UPSERT_RECORDS: &str = include_str!("upsert_tool_calls.sql");
