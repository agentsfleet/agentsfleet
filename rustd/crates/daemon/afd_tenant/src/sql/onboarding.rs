//! The one round trip the onboarding checklist is derived from.

/// Every derivable onboarding signal, in one round trip.
///
/// Six `EXISTS` subqueries rather than separate requests: the planner stops at
/// the first matching row, so none of these scans a table. The workspace
/// signals key on the `workspace_id` index and the tenant-model check on the
/// one-selected exclusion index of `model.tenant_models`.
///
/// `$2` is the steer-actor prefix, bound rather than inlined (RULE NSQ).
pub const SELECT_SIGNALS: &str = include_str!("onboarding/select_signals.sql");
