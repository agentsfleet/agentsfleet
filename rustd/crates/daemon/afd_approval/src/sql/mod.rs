//! Every statement the gate half of this crate runs, and nothing else; the
//! access-restriction and repository statements live in
//! [`super::restriction_sql`] and [`super::repository_sql`].
//!
//! A gate is PENDING while `resolved_at` is NULL — the schema's one marker
//! (`afd_db/schema/20261108122600_fleet_approvals.sql`). Every statement that answers a
//! gate is guarded on it, stamps it with `now()`, and counts what still waits
//! by it, so the `status` word and the marker cannot disagree about which rows
//! are open.

/// One page of a workspace's gates, NEWEST first.
///
/// The fleet name is joined rather than stored on the gate: an inbox row names
/// the fleet a person is being asked about, and a denormalised copy would go
/// stale the moment the fleet is renamed.
///
/// `COALESCE(z.name, '')` because the column is nullable and an inbox row with
/// a null name would be a card with a blank heading rather than an unnamed one.
///
/// # Newest first, because the page is now every state at once
///
/// This read was oldest-first while `status` was mandatory: the pending queue's
/// oldest row is its most urgent, being nearest its deadline. Now that an
/// absent `status` returns all five states, `LIMIT` picks from the whole
/// history, and oldest-first would make page one the fifty most ANCIENT gates
/// in the workspace — settled rows from months ago, with today's queue off the
/// page. The row still carries `expires_at`, so urgency is readable without
/// imposing its order on everyone.
///
/// # The keyset predicate compares uuid to uuid
///
/// `($5 = false OR (g.created_at, g.id) < ($6::timestamptz, $7::uuid))` is a TUPLE comparison and
/// not two `AND`ed inequalities: gates raised in the same millisecond are common
/// — one run parks several tools at once — and a naive `created_at < $6` would
/// skip every sibling of the cursor row.
///
/// It compares `g.id`, not `g.id::text`: a cast is not an indexable
/// expression, and the seek rides `idx_approvals_workspace_id_created_at_id`.
/// `$6` and `$7` bind as NULL when there is no cursor, which both casts accept;
/// the `$5 = false` arm is what actually excludes them.
///
/// # The name falls back to the address
///
/// `identity.users.display_name` is written once, at `user.created`, from the
/// provider's first and last name alone — there is no `user.updated` path.
/// Someone who signed up without a name has NULL there forever, so
/// [`RESOLVE_GATE`] captures `COALESCE(NULLIF(display_name, ''), email)`: the
/// browser lookup this replaced fell back to the address too, and this one runs
/// behind both authorization axes instead of an admin API call from a browser.
///
/// # `resolved_by_name` is read, never resolved
///
/// The decider's name is a COLUMN, written by [`RESOLVE_GATE`] at the moment
/// the decision was made. This read does not join `identity.users` and must not
/// start: joining it was measured at 157 shared buffers and 0.410ms against 7
/// and 0.169ms for the column, because the subject lookup is searched once per
/// row and, unlike the fleet-name join beside it, does not memoize — a page is
/// usually one fleet but rarely one decider.
///
/// # The status filter is the stored word
///
/// `($2 = '' OR g.status = $2)` names the column and nothing derived from it, so
/// a status page seeks `idx_approvals_workspace_id_status_created_at_id`
/// instead of reading the workspace's history for the few rows that match.
/// That holds only for a plan made with the filter's values, which is why
/// `Inbox::page` sends this statement unprepared.
/// `timed_out` is never stored: it is a `pending` gate past its deadline, so
/// that page binds `pending`, sets `$10`, and reads the same index.
///
/// `$1` workspace, `$2` status filter, `$3` fleet filter, `$4` type filter,
/// `$5` has-cursor, `$6` cursor instant, `$7` cursor id, `$8` limit, `$9` the
/// status an unanswered gate past its deadline reads as, `$10` whether only
/// gates past their deadline are wanted.
pub(crate) const SELECT_GATE_PAGE: &str = include_str!("select_gate_page.sql");

/// One gate by row id, workspace-scoped.
///
/// The scope is an AUTHORIZATION and not a filter: a valid gate id belonging to
/// another workspace resolves to no row, so a cross-tenant lookup leaks nothing
/// beyond "not found". `$1` gate, `$2` workspace, `$3` the status an
/// unanswered gate past its deadline reads as.
pub(crate) const SELECT_GATE_BY_ID: &str = include_str!("select_gate_by_id.sql");

/// Resolves one gate, and lifts any access restriction an approved
/// `access_restore` decision implies.
///
/// Two things about it are load-bearing:
///
/// The `WHERE resolved_at IS NULL` on the UPDATE is the whole race decision,
/// and it admits a gate past its deadline: nothing expires a gate, so an
/// answer two hours late lands as one on time does. A gate whose fleet is
/// archived is not updated; [`SELECT_GATE_BY_ACTION`] then finds it
/// unanswered.
/// Two operators answering one gate at the same instant both run this
/// statement, and exactly one updates a row — the loser's `RETURNING` is empty,
/// which is how the caller tells "I decided this" from "somebody already had".
/// A read-then-write would let both believe they won.
///
/// The `lifted` arm is why the resolve is one statement rather than two: an
/// `access_restore` card that is approved must delete the matching
/// `fleet.access_restrictions` row in the SAME transaction, or a crash between
/// them would leave a gate saying yes over a restriction that never cleared.
///
/// The arm trusts `approval_type`, `resource_namespace`, and `resource_name`
/// because only daemon code writes them:
/// [`super::restriction_sql::REQUEST_RESTORE`] is the one writer of
/// `access_restore`, and a run's question binds `question` with NULL resource
/// columns. Deny leaves the restriction in place.
///
/// The trailing count is how many of the fleet's gates still wait once this
/// action is answered, read in the same statement so the frame announcing the
/// answer costs no second round trip. A data-modifying CTE and the select
/// after it run on ONE snapshot (PostgreSQL, "Data-Modifying Statements in
/// WITH"), so the select still sees every row the update moved as pending;
/// excluding all of `resolved` — not one row of it, since a re-raised action
/// leaves more than one pending row and the update moves them together — is
/// what makes the count the state after the answer.
///
/// `$1` status, `$2` detail, `$3` resolver, `$4` action, `$5` fleet filter
/// (empty disables), `$6` approved status, `$7` access-restore gate type,
/// `$8` archived fleet status.
pub(crate) const RESOLVE_GATE: &str = include_str!("resolve_gate.sql");

/// Locks the fleet (`FOR KEY SHARE`) and chat thread (`FOR NO KEY UPDATE`) of
/// an open gate in canonical `fleet -> threads` order so [`RESOLVE_GATE`] takes
/// a fresh `READ COMMITTED` snapshot after any concurrent archive or card raise.
/// `$1` action, `$2` fleet filter (NULL disables).
pub(crate) const LOCK_GATE_FLEET_THREAD: &str = include_str!("lock_gate_fleet_thread.sql");

/// Locks a fleet (`FOR KEY SHARE`) and its chat thread (`FOR NO KEY UPDATE`) in
/// canonical `fleet -> threads` order so subsequent statements in the same
/// transaction read a fresh `READ COMMITTED` snapshot after any racing writer
/// commits.
/// `$1` `fleet_id`, `$2` `workspace_id`.
pub(crate) const LOCK_FLEET_THREAD: &str = include_str!("lock_fleet_thread.sql");

/// The gate an action already holds, newest first.
///
/// Read only when [`RESOLVE_GATE`] updated nothing, to tell a gate somebody
/// else already answered from one that was never there. A row found
/// `unanswered` is one the update skipped because its fleet is archived;
/// `updated_at` stands in for its `resolved_at`, and an empty resolver for its
/// `resolved_by`, only so the decode is total.
/// `$1` action, `$2` fleet filter (empty disables).
pub(crate) const SELECT_GATE_BY_ACTION: &str = include_str!("select_gate_by_action.sql");
