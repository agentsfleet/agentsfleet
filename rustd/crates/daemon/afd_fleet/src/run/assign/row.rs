//! Row types decoded from the turn-ledger assignment and ready-lane claim queries.

use af_core::id::Uuid7;
use afd_credential::provider::cache::PlatformKeyKey;
use jiff::Timestamp;

use crate::run::affinity::Fence;
use crate::run::envelope::{Acquired, HeadKind, HeadOrigin, Kind, Opened};
use crate::run::installed::FleetWithSession;
use crate::run::turn::{Delivery, Received};

/// Result row decoded from `claim_ready_lane.sql`: either a claimed head turn
/// (`claimed = true`) or the empty-queue sentinel (`claimed = false`, proving
/// `loops.active_turns` held zero rows in the same snapshot).
pub(super) enum ClaimRow {
    Claimed(Box<HeadTurn>),
    EmptyQueue,
}

#[derive(sqlx::FromRow)]
struct ClaimFlag {
    claimed: bool,
}

impl<'r> sqlx::FromRow<'r, sqlx::postgres::PgRow> for ClaimRow {
    fn from_row(row: &'r sqlx::postgres::PgRow) -> Result<Self, sqlx::Error> {
        if ClaimFlag::from_row(row)?.claimed {
            Ok(Self::Claimed(Box::new(HeadTurn::from_row(row)?)))
        } else {
            Ok(Self::EmptyQueue)
        }
    }
}

/// The turn row whose lane and fence the transaction just won.
#[derive(Debug, sqlx::FromRow)]
pub(super) struct HeadTurn {
    thread_id: Uuid7,
    thread_type: String,
    parent_thread_id: Option<Uuid7>,
    role_name: Option<String>,
    model_override: Option<String>,
    workspace_mode: Option<String>,
    subagent_spec: Option<sqlx::types::Json<crate::subagent::SubagentSpec>>,
    pub(super) fleet_id: Uuid7,
    predecessor_run_id: Option<Uuid7>,
    /// The lapsed holder whose attempt this assignment expired, if it was still active.
    pub(super) expired_runner_id: Option<Uuid7>,
    turn_id: Uuid7,
    workspace_id: Uuid7,
    durable_task_id: Option<Uuid7>,
    #[sqlx(flatten)]
    payload: TurnPayload,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    turn_created_at: Timestamp,
    redelivered: bool,
    fencing_token: i64,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    run_expires_at: Timestamp,
    pub(super) parked: bool,
    pub(super) keeper: Option<Uuid7>,
    reassigned: bool,
    earlier_runs: i64,
    tenant_id: Uuid7,
    #[sqlx(flatten)]
    memory: MemoryScope,
    #[sqlx(flatten)]
    setup: FleetWithSession,
    #[sqlx(flatten)]
    opened: OpenedRow,
}

#[derive(Debug, sqlx::FromRow)]
struct TurnPayload {
    actor: String,
    addressed: bool,
    event_type: String,
    request_json: String,
}

#[derive(Debug, sqlx::FromRow)]
struct MemoryScope {
    memory_reads_workspace: bool,
    memory_publishes_workspace: bool,
}

#[derive(Debug, sqlx::FromRow)]
struct OpenedRow {
    inserted: bool,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    opened_at: Timestamp,
    event_status: String,
    event_count: i64,
    budget_used_nanos: i64,
    catalogue_version: i64,
    platform_secret_id: Option<Uuid7>,
    platform_secret_digest: Option<String>,
    inputs_waiting: bool,
    host_run_version: i64,
    #[sqlx(flatten)]
    head: HeadRow,
}

#[derive(Debug, sqlx::FromRow)]
struct HeadRow {
    tasked: bool,
    may_resume_checkpoint: bool,
    judged: bool,
    #[sqlx(flatten)]
    origin: HeadOrigin,
}

impl HeadTurn {
    /// Build the same downstream envelope from the committed ledger payload.
    pub(super) fn acquired(self, fleet: &Uuid7, runner: &Uuid7) -> Acquired {
        let kind = if self.reassigned {
            Kind::Reassigned
        } else {
            Kind::Fresh
        };
        let delivery = self.opened.delivery();
        let OpenedRow {
            inserted,
            opened_at,
            event_count,
            budget_used_nanos,
            catalogue_version,
            platform_secret_id,
            platform_secret_digest,
            inputs_waiting,
            host_run_version,
            head:
                HeadRow {
                    tasked,
                    may_resume_checkpoint,
                    judged,
                    origin,
                },
            ..
        } = self.opened;
        let platform_key = platform_secret_id
            .zip(platform_secret_digest)
            .map(|(secret, digest)| PlatformKeyKey::observed(catalogue_version, secret, digest));
        let opened = Opened {
            received: Received {
                delivery,
                counters: inserted.then_some(afd_api_wire::tail::FleetCounters {
                    events_processed: event_count,
                    budget_used_nanos,
                }),
                opened_at,
            },
            tenant_id: self.tenant_id,
            catalogue_version,
            platform_key,
            memory: afd_api_wire::fleet::MemoryAccess {
                read: self.memory.memory_reads_workspace,
                publish: self.memory.memory_publishes_workspace,
            },
            inputs_waiting,
            head: if tasked {
                HeadKind::DurableTask
            } else {
                HeadKind::Plain
            },
            may_resume_checkpoint,
            judged,
            host_run_version,
            origin,
            setup: self.setup,
        };
        Acquired {
            predecessor_run_id: self.predecessor_run_id,
            lane_id: self.thread_id,
            lane_type: self.thread_type,
            parent_lane_id: self.parent_thread_id,
            role_name: self.role_name,
            model_override: self.model_override,
            workspace_mode: self.workspace_mode,
            subagent_spec: self.subagent_spec.map(|json| json.0),
            fleet_id: fleet.clone(),
            durable_task_id: self.durable_task_id,
            fence: Fence::from_i64(self.fencing_token),
            held_until: self.run_expires_at,
            kind,
            turn_id: self.turn_id,
            actor: self.payload.actor,
            addressed: self.payload.addressed,
            event_type: self.payload.event_type,
            request_json: self.payload.request_json,
            workspace_id: self.workspace_id.clone(),
            turn_created_at: self.turn_created_at,
            resume_park: self.parked && self.keeper.as_ref() == Some(runner) && kind == Kind::Fresh,
            redelivered: self.redelivered,
            earlier_runs: self.earlier_runs,
            opened,
        }
    }
}

impl OpenedRow {
    fn delivery(&self) -> Delivery {
        if self.inserted {
            Delivery::First
        } else if self.event_status == af_core::turn::status::RECEIVED {
            Delivery::Repeat
        } else {
            Delivery::Terminal
        }
    }
}
