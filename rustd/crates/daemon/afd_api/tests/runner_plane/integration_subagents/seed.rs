//! Fixture seeding for fenced runner subagent HTTP route tests.

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_wire::runner::{
    AssignedPolicy, CapabilityReport, HeartbeatRequest, NetworkPolicy, RegisterRequest, SandboxTier,
};
use af_wire::turn::TurnKind;
use afd_db::test_util::{FleetSeed, OwnedRows, TenantSeed, WorkspaceSeed, mint_id};
use afd_fleet::run::{Billed, Runs};
use afd_runner::Runners;
use afd_turns::{IncomingTurn, Key, Producer, Reply, Turns};

use crate::harness;

pub(crate) struct SubagentSeed {
    pub(crate) tenant: Uuid7,
    pub(crate) workspace: Uuid7,
    pub(crate) fleet: Uuid7,
    pub(crate) runner_id: Uuid7,
    pub(crate) run_id: Uuid7,
    pub(crate) fence: u64,
    pub(crate) token: String,
    pub(crate) runs: Runs,
    pub(crate) now: jiff::Timestamp,
}

async fn register_runner(
    database: &afd_db::Db,
    tag: &str,
    now: jiff::Timestamp,
) -> (Uuid7, String) {
    let runners = Runners::new(database.clone(), Entropy::new());
    let reg = runners
        .register(
            &RegisterRequest {
                host_id: Cow::Owned(format!("{tag}-host")),
                assigned_policy: AssignedPolicy {
                    durable_tasks_enabled: false,
                    decision_model_id: None,
                    sandbox_tier: SandboxTier::Firecracker,
                    network_policy: NetworkPolicy::AllowAll,
                    registry_allowlist: Vec::new(),
                    worker_count: 4,
                },
                labels: vec![Cow::Borrowed(tag)],
            },
            "fixture:operator",
            now,
        )
        .await
        .expect("register runner");
    runners
        .heartbeat(
            &reg.runner_id,
            &HeartbeatRequest {
                capability_report: Some(CapabilityReport {
                    durable_tasks_v1: false,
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
    (reg.runner_id, reg.token.expose().to_owned())
}

pub(crate) async fn seed_run(
    database: &afd_db::Db,
    cleanup: &mut OwnedRows,
    now: jiff::Timestamp,
) -> SubagentSeed {
    let (tenant, workspace, fleet) = (mint_id(), mint_id(), mint_id());
    let tag = format!("subagent-verb-{}", mint_id());
    cleanup.record("DELETE FROM identity.tenants WHERE id = $1", &tenant);
    cleanup.record_text("DELETE FROM runner.runners WHERE labels ? $1::text", &tag);

    let mut conn = database.acquire().await.expect("pooled connection");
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
    .name("subagent-http-fleet")
    .tags(&tags)
    .at(now)
    .insert(&mut *conn)
    .await
    .expect("fleet");
    drop(conn);

    let (runner_id, token) = register_runner(database, &tag, now).await;
    let bus = harness::bus().await;
    let turns = Turns::for_tests(database.clone(), bus.clone());
    let runs = Runs::new(database.clone(), bus, Entropy::new());
    let key = format!("subagent-http-seed-{fleet}");
    let _admitted = turns
        .admit_runnable(IncomingTurn {
            producer: Producer::Steer,
            key: Key::Repeated(&key),
            fleet: &fleet,
            workspace: &workspace,
            actor: "steer:fixture",
            event_type: TurnKind::Chat,
            request_json: r#"{"message":"delegate subagents"}"#,
            reply: Reply::None,
            sender_id: None,
        })
        .await
        .expect("admit");
    let acq = runs
        .select(&runner_id, &[])
        .await
        .expect("select")
        .expect("work");
    let billed = Billed {
        tenant_id: &tenant,
        posture: "platform",
        provider: "openai",
        model: "gpt-4o-mini",
    };
    let issued = runs
        .issue(&runner_id, &acq, billed, now)
        .await
        .expect("issue")
        .expect("issued");
    SubagentSeed {
        tenant,
        workspace,
        fleet,
        runner_id,
        run_id: issued.run_id,
        fence: acq.fence.as_u64(),
        token,
        runs,
        now,
    }
}

pub(super) async fn count_child_lanes(database: &afd_db::Db, fleet: &Uuid7) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM loops.threads WHERE fleet_id = $1 AND thread_type = 'subagent'",
    )
    .bind(fleet)
    .fetch_one(&mut *database.acquire().await.expect("conn"))
    .await
    .expect("count child lanes")
}
