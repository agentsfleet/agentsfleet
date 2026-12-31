//! Live runner and turn fixtures for timer writes.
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

use super::TimerVerbSeed;
use crate::harness;

async fn seed_timer_verb_fleet(
    database: &afd_db::Db,
    cleanup: &mut OwnedRows,
    now: jiff::Timestamp,
) -> (Uuid7, Uuid7, Uuid7, String) {
    let tenant = mint_id();
    let workspace = mint_id();
    let fleet = mint_id();
    let tag = format!("timer-verb-{}", mint_id());
    cleanup.record("DELETE FROM identity.tenants WHERE id = $1", &tenant);
    cleanup.record_text("DELETE FROM runner.runners WHERE labels ? $1::text", &tag);

    let mut conn = database.acquire().await.expect("pooled connection");
    TenantSeed::new(&tenant)
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("seed tenant");
    WorkspaceSeed::new(&workspace, &tenant)
        .at(now)
        .insert(&mut *conn)
        .await
        .expect("seed workspace");
    let tags = [tag.as_str()];
    FleetSeed::new(
        &fleet,
        &workspace,
        &tenant,
        afd_state::FleetStatus::Active.as_str(),
    )
    .name("runner-timer-verb-fleet")
    .tags(&tags)
    .at(now)
    .insert(&mut *conn)
    .await
    .expect("seed fleet");
    (tenant, workspace, fleet, tag)
}

async fn register_runner(
    database: &afd_db::Db,
    tag: &str,
    now: jiff::Timestamp,
) -> afd_runner::Enrolled {
    let runners = Runners::new(database.clone(), Entropy::new());
    let registered = runners
        .register(
            &RegisterRequest {
                host_id: Cow::Owned(format!("{tag}-host")),
                assigned_policy: AssignedPolicy {
                    durable_tasks_enabled: false,
                    decision_model_id: None,
                    sandbox_tier: SandboxTier::Firecracker,
                    network_policy: NetworkPolicy::AllowAll,
                    registry_allowlist: Vec::new(),
                    worker_count: 1,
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
            &registered.runner_id,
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
        .expect("heartbeat runner");

    registered
}

pub(super) async fn seed_timer_verb_run(
    database: &afd_db::Db,
    cleanup: &mut OwnedRows,
    now: jiff::Timestamp,
    source: (Producer, &str, TurnKind),
) -> TimerVerbSeed {
    let (tenant, workspace, fleet, tag) = seed_timer_verb_fleet(database, cleanup, now).await;

    let registered = register_runner(database, &tag, now).await;
    let bus = harness::bus().await;
    let turns = Turns::for_tests(database.clone(), bus.clone());
    let runs = Runs::new(database.clone(), bus, Entropy::new());
    admit_timer_request(&turns, &fleet, &workspace, source).await;
    let acquired = runs
        .select(&registered.runner_id, &[])
        .await
        .expect("select waiting work")
        .expect("runnable turn");
    let issued = runs
        .issue(
            &registered.runner_id,
            &acquired,
            Billed {
                tenant_id: &tenant,
                posture: "platform",
                provider: "openai",
                model: "gpt-4o-mini",
            },
            now,
        )
        .await
        .expect("issue run")
        .expect("issued run");

    TimerVerbSeed {
        fleet,
        run_id: issued.run_id,
        fence: acquired.fence.as_u64(),
        token: registered.token.expose().to_owned(),
        turns,
    }
}

async fn admit_timer_request(
    turns: &Turns,
    fleet: &Uuid7,
    workspace: &Uuid7,
    source: (Producer, &str, TurnKind),
) {
    let _admitted = turns
        .admit_runnable(IncomingTurn {
            producer: source.0,
            key: Key::Repeated("timer-verb-seed-turn"),
            fleet,
            workspace,
            actor: source.1,
            event_type: source.2,
            request_json: r#"{"message":"arm a timer"}"#,
            reply: Reply::None,
            sender_id: None,
        })
        .await
        .expect("admit seed turn");
}
