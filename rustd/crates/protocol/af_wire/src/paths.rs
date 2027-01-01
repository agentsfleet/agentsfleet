//! Wire paths, the runner token prefix, and the run wire version.
//!
//! Single-sourced here because the router and every client must spell a path
//! identically, and a path built by concatenation at two call sites is two
//! paths that drift.
//!
//! Each route is composed with `concatcp!` from the segments below, so the
//! daemon's router, its published API document and the runner's client read
//! one spelling. A segment renamed here moves every route under it.

use const_format::concatcp;

/// Machine-owned runner path prefix.
pub const RUNNERS: &str = "/v1/runners";

/// Platform operator runner administration.
pub const ADMIN_RUNNERS: &str = "/v1/admin/runners";

/// `POST`: a platform operator rotates one workspace's checkpoint key.
pub const ADMIN_CHECKPOINT_KEY_ROTATE: &str =
    "/v1/admin/workspaces/{workspace_id}/checkpoint-key/rotate";

/// A tenant's own runners.
pub const TENANT_RUNNERS: &str = "/v1/tenants/me/runners";

/// One of the calling tenant's runners.
pub const TENANT_RUNNER: &str = concatcp!(TENANT_RUNNERS, "/{runner_id}");

/// Runner-token prefix. The wire contract for the machine principal — the daemon
/// mints and validates it, and the host checks it before the run loop.
pub const RUNNER_TOKEN_PREFIX: &str = "agt_r";

/// `GET /v1/runners/me` — read-only self status, which does not bump liveness.
pub const RUNNER_SELF: &str = concatcp!(RUNNERS, "/me");

/// Four independently flow-controlled lanes on one authenticated native connection.
pub const RUNNER_STREAM: &str = concatcp!(RUNNER_SELF, "/stream");

/// Collection prefix for fenced per-run operations; the collection accepts no POST.
pub const RUNNER_RUNS: &str = concatcp!(RUNNER_SELF, "/runs");

/// Trailing segment of `GET`/`POST /v1/runners/me/runs/{run_id}/memory` — durable fleet memory.
pub const RUN_MEMORY_SUFFIX: &str = "memory";

/// Trailing segment of `POST /v1/runners/me/runs/{run_id}/memory/recall` — a
/// search past the load window. Bare for the reason
/// [`RUN_ITEMS_SUFFIX`] gives.
pub const RUNNER_MEMORY_RECALL_SUFFIX: &str = "recall";

/// `POST /v1/runners/me/credentials/mint` — on-demand credential mint.
pub const RUNNER_CREDENTIALS_MINT: &str = concatcp!(RUNNER_SELF, "/credentials/mint");

/// Trailing segment of the per-run items sub-resource.
///
/// A bare segment rather than a joined constant: `run_id` is a path parameter,
/// so the full path is `{RUNNER_RUNS}/{run_id}/{RUN_ITEMS_SUFFIX}`.
pub const RUN_ITEMS_SUFFIX: &str = "items";
/// Run-scoped immutable delivery.
pub const RUN_ARTIFACTS_SUFFIX: &str = "artifacts";

/// Trailing segment of the per-run schedules sub-resource: the schedules of
/// the fleet the run runs. See [`RUN_ITEMS_SUFFIX`] for why it is a
/// bare segment.
pub const RUN_SCHEDULES_SUFFIX: &str = "schedules";

/// Trailing segment of the per-run timers sub-resource: durable one-shot
/// timers and recurring crons armed by the fleet the run runs.
pub const RUN_TIMERS_SUFFIX: &str = "timers";

/// Trailing segment of the per-run custom subagent roles sub-resource.
pub const RUN_SUBAGENT_ROLES_SUFFIX: &str = "subagent_roles";

/// Trailing segment of the per-run asynchronous subagents sub-resource.
pub const RUN_SUBAGENTS_SUFFIX: &str = "subagents";

/// Trailing segment of the per-run triggers sub-resource: what may wake the
/// fleet the run runs. See [`RUN_ITEMS_SUFFIX`] for why it is a bare segment.
pub const RUN_TRIGGERS_SUFFIX: &str = "triggers";

/// Trailing segment of the per-run access sub-resource: a request for one
/// secret or integration a person approves. See [`RUN_ITEMS_SUFFIX`].
pub const RUN_ACCESS_SUFFIX: &str = "access";
/// A held run's searches through the platform web vendors.
pub const RUN_SEARCHES_SUFFIX: &str = "searches";
/// A held run's vendor page reads.
pub const RUN_EXTRACTS_SUFFIX: &str = "extracts";

/// Trailing segment of one schedule's runs: its history, and where a run is
/// created to fire it now. Bare, beneath `{RUN_SCHEDULES_SUFFIX}/{schedule_id}`.
pub const SCHEDULE_RUNS_SUFFIX: &str = "runs";

/// Trailing segment of the per-run messages sub-resource: a line said to
/// the event's thread before the answer. See [`RUN_ITEMS_SUFFIX`].
pub const RUN_MESSAGES_SUFFIX: &str = "messages";

/// Trailing segment of the per-run notifications sub-resource: a push
/// notification sent by the daemon on behalf of the held run.
pub const RUN_NOTIFICATIONS_SUFFIX: &str = "notifications";

/// Trailing segment of the per-run steers sub-resource: work the held
/// fleet puts on another fleet in its workspace. See [`RUN_ITEMS_SUFFIX`].
pub const RUN_STEERS_SUFFIX: &str = "steers";

/// Trailing segment of the per-run fleets sub-resource: the fleets of the
/// held fleet's workspace. See [`RUN_ITEMS_SUFFIX`].
pub const RUN_FLEETS_SUFFIX: &str = "fleets";

/// Trailing segment of one fleet's recent events, beneath
/// `{RUN_FLEETS_SUFFIX}/{fleet_id}`.
pub const FLEET_TURNS_SUFFIX: &str = "turns";

/// One held run, the root every per-run route sits under. The router
/// matches `{run_id}`; the runner puts the run's id in its place.
const RUN: &str = concatcp!(RUNNER_RUNS, "/{run_id}/");

/// A held run's fleet memory: `GET` loads it, `POST` captures into it.
pub const RUN_MEMORY: &str = concatcp!(RUN, RUN_MEMORY_SUFFIX);

/// `POST` — a search of the held run's fleet memory past the load window.
pub const RUN_MEMORY_RECALL: &str = concatcp!(RUN_MEMORY, "/", RUNNER_MEMORY_RECALL_SUFFIX);

/// `POST` — finished calls' full records for a held run.
pub const RUN_ITEMS: &str = concatcp!(RUN, RUN_ITEMS_SUFFIX);
/// Upload a generated file before settlement.
pub const RUN_ARTIFACTS: &str = concatcp!(RUN, RUN_ARTIFACTS_SUFFIX);

/// `GET`/`POST` — the held fleet's schedules.
pub const RUN_SCHEDULES: &str = concatcp!(RUN, RUN_SCHEDULES_SUFFIX);

/// `PATCH`/`DELETE` — one schedule the held fleet made.
pub const RUN_SCHEDULE: &str = concatcp!(RUN_SCHEDULES, "/{schedule_id}");

/// `GET`/`POST` — one schedule's runs.
pub const RUN_SCHEDULE_RUNS: &str = concatcp!(RUN_SCHEDULE, "/", SCHEDULE_RUNS_SUFFIX);

/// `GET`/`POST` — the held fleet's armed PostgreSQL timers and crons.
pub const RUN_TIMERS: &str = concatcp!(RUN, RUN_TIMERS_SUFFIX);

/// `DELETE` — cancel one armed timer of the held fleet.
pub const RUN_TIMER: &str = concatcp!(RUN_TIMERS, "/{timer_id}");

/// `POST` — register a reusable custom subagent role scoped to the root lane.
pub const RUN_SUBAGENT_ROLES: &str = concatcp!(RUN, RUN_SUBAGENT_ROLES_SUFFIX);

/// `GET`/`POST`/`DELETE` — list, invoke, or kill all asynchronous subagents.
pub const RUN_SUBAGENTS: &str = concatcp!(RUN, RUN_SUBAGENTS_SUFFIX);

/// `DELETE` — recursively terminate one asynchronous subagent and its descendants.
pub const RUN_SUBAGENT: &str = concatcp!(RUN_SUBAGENTS, "/{child_id}");

/// `POST` — send an asynchronous message to a parent, child, or peer subagent lane.
pub const RUN_SUBAGENT_MESSAGES: &str = concatcp!(RUN_SUBAGENTS, "/", RUN_MESSAGES_SUFFIX);

/// `GET`/`POST` — the held fleet's triggers.
pub const RUN_TRIGGERS: &str = concatcp!(RUN, RUN_TRIGGERS_SUFFIX);

/// `DELETE` — one trigger the held fleet holds.
pub const RUN_TRIGGER: &str = concatcp!(RUN_TRIGGERS, "/{trigger_id}");

/// `POST` — the held fleet asks for one secret or integration.
pub const RUN_ACCESS: &str = concatcp!(RUN, RUN_ACCESS_SUFFIX);
/// Search the web for a held run.
pub const RUN_SEARCHES: &str = concatcp!(RUN, RUN_SEARCHES_SUFFIX);
/// Read a web page for a held run.
pub const RUN_EXTRACTS: &str = concatcp!(RUN, RUN_EXTRACTS_SUFFIX);

/// `POST` — a line said to the held event's thread.
pub const RUN_MESSAGES: &str = concatcp!(RUN, RUN_MESSAGES_SUFFIX);

/// `POST` — a push notification sent by the daemon for the held run.
pub const RUN_NOTIFICATIONS: &str = concatcp!(RUN, RUN_NOTIFICATIONS_SUFFIX);

/// `POST` — work the held fleet puts on another fleet in its workspace.
pub const RUN_STEERS: &str = concatcp!(RUN, RUN_STEERS_SUFFIX);

/// `GET` — the fleets of the held fleet's workspace.
pub const RUN_FLEETS: &str = concatcp!(RUN, RUN_FLEETS_SUFFIX);

/// `GET` — one fleet's recent events, as the held fleet reads them.
pub const RUN_FLEET_TURNS: &str = concatcp!(RUN_FLEETS, "/{fleet_id}/", FLEET_TURNS_SUFFIX);

/// Physical decision reservations owned by the existing fenced run.
pub const RUN_DURABLE_TASK_DECISIONS: &str = concatcp!(RUN, "durable_tasks/decisions");

/// Original-owner accounting for one reserved physical decision call.
pub const RUN_DURABLE_TASK_DECISION: &str = concatcp!(RUN_DURABLE_TASK_DECISIONS, "/{call_id}");

/// Complete pending human messages under the current run.
pub const RUN_DURABLE_TASK_INPUTS: &str = concatcp!(RUN, "durable_tasks/inputs");
/// One model-written durable task binding (`task_start` or `task_input`).
pub const RUN_DURABLE_TASK_BINDINGS: &str = concatcp!(RUN, "durable_tasks/bindings");
/// Fenced lifecycle control (`pause`, `resume`, `cancel`) over one fleet task.
pub const RUN_DURABLE_TASK_CONTROL: &str =
    concatcp!(RUN, "durable_tasks/{durable_task_id}/control");
/// Read-only listing of workspace files in a same-fleet durable task's committed checkpoint.
pub const RUN_DURABLE_TASK_FILES: &str = concatcp!(RUN, "durable_tasks/{durable_task_id}/files");
/// Read-only verified download of one workspace file from a same-fleet durable task's checkpoint.
pub const RUN_DURABLE_TASK_FILE_DOWNLOAD: &str = concatcp!(RUN_DURABLE_TASK_FILES, "/download");
/// Immutable native publication collection and recovery watermark reads.
pub const RUN_DURABLE_TASK_EFFECTS: &str = concatcp!(RUN, "durable_tasks/effects");
/// One native publication and its attributable remote receipt.
pub const RUN_DURABLE_TASK_EFFECT: &str = concatcp!(RUN_DURABLE_TASK_EFFECTS, "/{effect_id}");

/// Original source reply or current-boundary input application acknowledgement.
pub const RUN_DURABLE_TASK_INPUT_RECEIPTS: &str = concatcp!(RUN, "durable_tasks/input-receipts");
/// Native immutable capture plan allocation.
pub const RUN_DURABLE_TASK_CHECKPOINTS: &str = concatcp!(RUN, "durable_tasks/checkpoints");
/// Complete compatible manifest publication.
pub const RUN_DURABLE_TASK_CHECKPOINT: &str =
    concatcp!(RUN_DURABLE_TASK_CHECKPOINTS, "/{checkpoint_id}");
/// One immutable bounded base/overlay page.
pub const RUN_DURABLE_TASK_CHECKPOINT_PAGE: &str =
    concatcp!(RUN_DURABLE_TASK_CHECKPOINT, "/pages/{page_id}");
/// Native object registration and bounded restore reads.
pub const RUN_DURABLE_TASK_CHECKPOINT_OBJECTS: &str =
    concatcp!(RUN_DURABLE_TASK_CHECKPOINT, "/objects");
/// Immutable ciphertext descriptors and conditional upload authorizations.
pub const RUN_DURABLE_TASK_CHECKPOINT_UPLOADS: &str =
    concatcp!(RUN_DURABLE_TASK_CHECKPOINT, "/uploads");
/// Restore-pin bootstrap and bounded transfer refresh.
pub const RUN_DURABLE_TASK_CHECKPOINT_AUTHORIZATIONS: &str =
    concatcp!(RUN_DURABLE_TASK_CHECKPOINT, "/authorizations");
/// One native reader/writer pin renewal.
pub const RUN_DURABLE_TASK_CHECKPOINT_PIN: &str =
    concatcp!(RUN_DURABLE_TASK_CHECKPOINT, "/pins/{pin_id}");
