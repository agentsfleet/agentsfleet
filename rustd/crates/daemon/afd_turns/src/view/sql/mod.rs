//! A turn's event — every statement that opens, records or closes one on
//! `thread.turns`, in one place.
//!
//! Each is a `.sql` file beside this module, schema-qualified (RULE NSQ), and
//! checked against the rebuilt schema by `afd_db`'s
//! `test_every_sql_file_prepares`.
//!
//! # Why the statements are public and the reads are not
//!
//! A write here binds a caller's domain type — an [`Acquired`] run, a gate's
//! `Refusal`, a runner's verdict — and those types belong to the runner plane.
//! Moving the binding down here would drag them with it and invert the
//! layering, so the writers keep their `bind` chains and this module owns the
//! one text each of them runs. That is the whole of what was wrong before:
//! `afd_approval` carried a byte-identical copy of [`INSERT_TURN`]
//! because reaching the original meant depending on 25,500 lines of runner
//! plane to reuse ten lines of SQL.
//!
//! The READS bind nothing from anywhere else — a filter, a cursor, a limit —
//! so they are verbs on [`History`](crate::view::History) rather than exported text.
//!
//! # The database owns every stamp
//!
//! `created_at` and `updated_at` are written by `now()`; no writer binds an
//! instant. An event is named by its turn's `id`, the table's key, which the
//! wire still calls `turn_id`.
//!
//! [`Acquired`]: https://docs.rs/afd_fleet

/// Record a history-only event, or open an admitted turn's event.
///
/// The conflict arm on `id` is the idempotence boundary for redelivery: the
/// same event arriving twice holds one row, so a retrying producer cannot
/// double-run a fleet. A fresh row has no turn behind it, so it is
/// written opened and settled: a receipt no assignment takes. A conflict meets the
/// admitted turn intake wrote and opens its event, once, which is also what
/// makes a retried approval resolve continue its run exactly once.
///
/// The arm converges rather than doing nothing, because two writers race for
/// this row and only one of them knows the predecessor. `COALESCE` keeps a
/// predecessor whichever writer arrives with it, and never overwrites one
/// already stored, so a redelivery that knows nothing cannot clear one.
///
/// `inserted` is true when THIS call opened the event: a fresh row, or a
/// conflict that met a turn not yet opened. The fleet's activity counter
/// moves on exactly those (`trg_turns_count_inserted_opened` and
/// `trg_turns_count_opened`, `afd_db/schema/20261108125100_thread_turns.sql`).
///
/// The `DO UPDATE` is deliberately UNCONDITIONAL. A filtered `DO UPDATE` that
/// matches no row updates nothing, `RETURNING` then yields nothing, and both
/// callers read this statement with `fetch_one`. Adding that guard turns every
/// redelivery into `RowNotFound` — on the receive path, which decides whether
/// a fleet has already paid.
///
/// `$1` fleet, `$2` turn, or NULL to mint one, `$3` workspace, `$4` actor,
/// `$5` type, `$6` body, `$7` the turn it resumes, `$8` status.
/// Bind `$6` with `sqlx::types::Json`: cached statements retain that parameter's
/// database type, so mixing text and JSONB binary encodings corrupts later writes.
pub const INSERT_TURN: &str = include_str!("insert_turn.sql");

/// Access receipts on active workspace fleets not explicitly restricted from a
/// stored vault resource: workspace, name, actor, type, status, metadata,
/// active fleet status, and vault namespace.
pub(crate) const INSERT_ACCESS_ACTIVITY: &str = include_str!("insert_access_activity.sql");
pub(crate) const INSERT_TENANT_ACCESS_ACTIVITY: &str =
    include_str!("insert_tenant_access_activity.sql");

/// End an event at a gate, naming what refused it.
///
/// Guarded on `status = $5` — always [`status::RECEIVED`] — so a terminal row
/// is NEVER reopened. A request arriving after a `gate_blocked` is a new
/// delivery with its own row (RULE IDMP), not a resurrection of this one.
///
/// No row is not an error: it means the row was already terminal, which
/// happens when a refused delivery's earlier acknowledgement was lost. When the
/// guard matched, the closing carries the terminal row and the fleet facts the
/// live tail's completion frame publishes — its status, its pending gate
/// count, and its two activity counters — so ending a run costs one statement.
/// [`Closed`](crate::view::Closed) decodes it.
///
/// `NULLIF($6, '')` keeps an empty detail `NULL`, so a consumer testing
/// `IS NULL` cannot be fooled by an empty string.
///
/// `$1` fleet, `$2` event, `$3` new status, `$4` failure reason, `$5` the
/// status this transition is guarded on, `$6` detail, `$7` the gate status that
/// counts as pending.
///
/// [`status::RECEIVED`]: af_core::turn::status::RECEIVED
pub const UPDATE_TURN_FAILURE: &str = include_str!("update_turn_failure.sql");

/// End an event with the runner's verdict.
///
/// The sibling of [`UPDATE_TURN_FAILURE`] and guarded the same way, on
/// `status = $8`. A terminal row is never reopened, so a redelivery whose
/// acknowledgement was lost yields no row and the settled result stands. A
/// check-then-write would let two reports of one event race, and the second
/// would overwrite the first.
///
/// `failure_reason` and `failure_detail` are NULL on a clean run, structurally
/// rather than by convention — the caller's verdict type has nowhere to carry a
/// cause on the succeeded arm. The trace is written here and nowhere else, so
/// a report the fence refuses writes neither the answer nor the trace.
///
/// `$1` fleet, `$2` event, `$3` new status, `$4` response text, `$5` tokens,
/// `$6` wall milliseconds, `$7` failure reason, `$8` the status this transition
/// is guarded on, `$9` failure detail, `$10` the gate status that counts as
/// pending, `$11` the run's tool trace as JSON text, or NULL, `$12` the waiting
/// status and `$13` the continuation turn kind used to resolve an already-admitted continuation.
pub const UPDATE_TURN_RESULT: &str = include_str!("update_turn_result.sql");

/// Open, as received, the event of each admitted turn a run took in.
///
/// One statement however many: `$1` fleet, `$2` the turns' ids, `$3` the
/// run's turn, `$4` [`status::RECEIVED`]. A turn keeps the instant intake gave
/// it, so a thread page that listed it waiting keeps it under the same cursor
/// key.
pub const OPEN_FOLDED_EVENTS: &str = include_str!("open_folded_events.sql");

/// [`UPDATE_TURN_RESULT`] for many events in one statement: `$2` is
/// the list of event ids, every other parameter as there.
pub const CLOSE_FOLDED_EVENTS: &str = include_str!("close_folded_events.sql");

/// A fleet's activity counters as the database has them, by primary key.
///
/// Answers exactly one row for any fleet id, zeros for a fleet with no counter
/// row: the trigger that maintains the row creates it on the first opened event, so a
/// fleet that has never run has none. Two correlated subselects rather than a
/// join, and never an inner one: an inner join drops a fleet that has never
/// run, and `LEFT JOIN` plans as a hash join over every counter row.
///
/// `$1` fleet.
pub const SELECT_FLEET_COUNTERS: &str = include_str!("select_fleet_counters.sql");

/// Whether the newest size notice of a scope in a fleet's history is a refusal.
///
/// `$1` fleet, `$2` the history-only type, `$3` the refusal kind, `$4` the
/// resumed kind, `$5` scope, `$6` task id, or an empty string for a turn save.
/// No row means the scope never raised one.
pub(crate) const LATEST_SAVE_NOTICE: &str = include_str!("latest_save_notice.sql");
