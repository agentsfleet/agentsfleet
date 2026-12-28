//! Shared fixtures for cross-turn asynchronous subagent integration suites.

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_wire::report::{Outcome, ReportCheckpoint, ReportRequest, ReportTelemetry};
use af_wire::runner::{
    AssignedPolicy, CapabilityReport, HeartbeatRequest, NetworkPolicy, RegisterRequest, SandboxTier,
};
use af_wire::subagent_verb::{ShareOverlay, WorkspaceMode};
use af_wire::turn::TurnKind;
use afd_db::test_util::{FleetSeed, OwnedRows, TenantSeed, WorkspaceSeed, mint_id};
use afd_fleet::run::write_fence::WriteFence;
use afd_fleet::run::{Billed, Standing};
use afd_fleet::subagent::{InvokeSubagent, SpawnedSubagent};
use afd_turns::{IncomingTurn, Key, Producer, Reply, Turns};

use crate::support::Fixtures;

pub(super) struct SeededTree {
    pub(super) tenant: Uuid7,
    pub(super) workspace: Uuid7,
    pub(super) fleet: Uuid7,
    pub(super) runner_id: Uuid7,
    pub(super) parent_run_id: Uuid7,
    pub(super) parent_turn_id: Uuid7,
    pub(super) parent_fence: u64,
    pub(super) parent_standing: Standing,
    pub(super) now: jiff::Timestamp,
}

impl SeededTree {
    pub(super) fn parent_guard(&self) -> WriteFence {
        WriteFence::new(
            self.runner_id.clone(),
            self.parent_run_id.clone(),
            self.parent_fence,
        )
    }

    pub(super) const fn billed(&self) -> Billed<'_> {
        Billed {
            tenant_id: &self.tenant,
            posture: "platform",
            provider: "openai",
            model: "gpt-4o-mini",
        }
    }
}

async fn seed_runner(fixtures: &Fixtures, tag: &str, now: jiff::Timestamp) -> Uuid7 {
    let reg = fixtures
        .runners()
        .register(
            &RegisterRequest {
                host_id: Cow::Owned(format!("{tag}-host")),
                assigned_policy: AssignedPolicy {
                    durable_tasks_enabled: true,
                    decision_model_id: None,
                    sandbox_tier: SandboxTier::Firecracker,
                    network_policy: NetworkPolicy::AllowAll,
                    registry_allowlist: Vec::new(),
                    worker_count: 16,
                },
                labels: vec![Cow::Borrowed(tag)],
            },
            "fixture:operator",
            now,
        )
        .await
        .expect("register");
    fixtures
        .runners()
        .heartbeat(
            &reg.runner_id,
            &HeartbeatRequest {
                capability_report: Some(CapabilityReport {
                    durable_tasks_v1: true,
                    build_id: None,
                    engine: af_wire::runner::SandboxEngine::Firecracker,
                    isolation: af_wire::runner::Isolation::HardwareVm,
                    kvm: af_wire::runner::Kvm::Usable,
                    sandboxes_max: None,
                }),
                ..afd_runner::NO_REPORT
            },
            None,
            now,
        )
        .await
        .expect("heartbeat");
    reg.runner_id
}

pub(super) async fn seed_tree(fixtures: &Fixtures, cleanup: &mut OwnedRows) -> SeededTree {
    let now = fixtures.enrolled_at();
    let (tenant, workspace, fleet) = (mint_id(), mint_id(), mint_id());
    let tag = format!("subagent-tree-{}", mint_id());
    cleanup.record("DELETE FROM identity.tenants WHERE id = $1", &tenant);
    cleanup.record_text("DELETE FROM runner.runners WHERE labels ? $1::text", &tag);

    let mut conn = fixtures.database.acquire().await.expect("conn");
    TenantSeed::new(&tenant)
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("tenant");
    WorkspaceSeed::new(&workspace, &tenant)
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("workspace");
    let tags = [tag.as_str()];
    FleetSeed::new(
        &fleet,
        &workspace,
        &tenant,
        afd_state::FleetStatus::Active.as_str(),
    )
    .name("subagent-fleet")
    .tags(&tags)
    .at(now)
    .insert(&mut *conn)
    .await
    .expect("fleet");
    drop(conn);

    let runner_id = seed_runner(fixtures, &tag, now).await;
    let turns = Turns::new(
        fixtures.database.clone(),
        fixtures.bus().clone(),
        Entropy::new(),
    );
    let key = format!("subagent-root-{fleet}");
    let _admitted = turns
        .admit_runnable(IncomingTurn {
            producer: Producer::Steer,
            key: Key::Repeated(&key),
            fleet: &fleet,
            workspace: &workspace,
            actor: "steer:fixture",
            event_type: TurnKind::Chat,
            request_json: r#"{"message":"orchestrate subagents"}"#,
            reply: Reply::None,
            sender_id: None,
        })
        .await
        .expect("admit");
    let acq = fixtures
        .runs()
        .select(&runner_id, &[])
        .await
        .expect("select")
        .expect("runnable");
    let billed = Billed {
        tenant_id: &tenant,
        posture: "platform",
        provider: "openai",
        model: "gpt-4o-mini",
    };
    let issued = fixtures
        .runs()
        .issue(&runner_id, &acq, billed, now)
        .await
        .expect("issue")
        .expect("issued");
    let standing = fixtures
        .plane()
        .standing(&runner_id, issued.run_id.clone(), acq.fence.as_u64())
        .await
        .expect("parent standing");
    SeededTree {
        tenant,
        workspace,
        fleet,
        runner_id,
        parent_run_id: issued.run_id,
        parent_turn_id: acq.turn_id,
        parent_fence: acq.fence.as_u64(),
        parent_standing: standing,
        now,
    }
}

pub(super) async fn invoke_child(
    fixtures: &Fixtures,
    standing: &Standing,
    guard: &WriteFence,
    type_name: Option<&str>,
    role: &str,
    workspace: WorkspaceMode,
    now: jiff::Timestamp,
) -> SpawnedSubagent {
    fixtures
        .runs()
        .invoke_subagent(
            standing,
            InvokeSubagent {
                type_name,
                role,
                prompt: "Execute delegated slice",
                model: None,
                workspace,
            },
            guard,
            now,
        )
        .await
        .expect("invoke subagent")
}

pub(super) async fn open_child_run(
    fixtures: &Fixtures,
    tree: &SeededTree,
    expected_lane: &Uuid7,
) -> (Uuid7, u64, Standing) {
    let acq = fixtures
        .runs()
        .select(&tree.runner_id, &[])
        .await
        .expect("select child")
        .expect("child runnable");
    assert_eq!(&acq.lane_id, expected_lane);
    let issued = fixtures
        .runs()
        .issue(&tree.runner_id, &acq, tree.billed(), tree.now)
        .await
        .expect("issue child")
        .expect("issued child");
    let standing = fixtures
        .plane()
        .standing(&tree.runner_id, issued.run_id.clone(), acq.fence.as_u64())
        .await
        .expect("child standing");
    (issued.run_id, acq.fence.as_u64(), standing)
}

pub(super) fn simple_report<'a>(
    run_id: &'a Uuid7,
    turn_id: &'a Uuid7,
    fence: u64,
    outcome: Outcome,
    response_text: &'a str,
    share_overlay: Option<ShareOverlay<'a>>,
) -> ReportRequest<'a> {
    ReportRequest {
        effort_fallback: None,
        artifacts: Vec::new(),
        run_id: Cow::Borrowed(run_id.as_str()),
        turn_id: Cow::Borrowed(turn_id.as_str()),
        fencing_token: fence,
        outcome,
        failure_reason: None,
        failure_detail: Cow::Borrowed(""),
        response_text: Cow::Borrowed(response_text),
        tokens: 10,
        requests: af_wire::usage::RequestLines::default(),
        telemetry: ReportTelemetry {
            time_to_first_token_ms: 0,
            wall_ms: 100,
            segments: None,
        },
        checkpoint: ReportCheckpoint {
            last_turn_id: Cow::Borrowed(turn_id.as_str()),
        },
        tool_calls: None,
        parked_until: None,
        durable_task: None,
        folded_through_sequence: None,
        memory: Vec::new(),
        share_overlay,
    }
}
