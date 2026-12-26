//! Concurrent assigners across simulated replicas claim disjoint ready lanes
//! via `SKIP LOCKED` with zero collisions, zero rollbacks, and strict tag matching.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration test fails loudly on unmet setup preconditions"
)]

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use af_core::{clock, id::Uuid7};
use af_crypto::entropy::Entropy;
use af_wire::runner::{AssignedPolicy, NetworkPolicy, RegisterRequest, SandboxTier};
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_fleet::run::Runs;
use afd_runner::Runners;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use tokio::sync::Barrier;

const TAGS: [&str; 4] = ["gpu-a", "gpu-b", "arm64", "highmem"];
const LANES_PER_TAG: usize = 16;
const TOTAL_LANES: usize = TAGS.len() * LANES_PER_TAG;
const ASSIGNERS_PER_REPLICA: usize = TAGS.len();

struct LaneSpec {
    fleet_id: Uuid7,
    tag: &'static str,
}

async fn seed_runner(runners: &Runners, host_id: &str, tag: &'static str, now: Timestamp) -> Uuid7 {
    runners
        .register(
            &RegisterRequest {
                host_id: Cow::Borrowed(host_id),
                assigned_policy: AssignedPolicy {
                    durable_tasks_enabled: false,
                    decision_model_id: None,
                    sandbox_tier: SandboxTier::Firecracker,
                    network_policy: NetworkPolicy::AllowAll,
                    registry_allowlist: Vec::new(),
                    worker_count: 8,
                },
                labels: vec![Cow::Borrowed(tag)],
            },
            "fixture:operator",
            now,
        )
        .await
        .expect("register tagged runner")
        .runner_id
}

async fn seed_tagged_lane(
    database: &afd_db::Db,
    tenant: &Uuid7,
    workspace: &Uuid7,
    tag: &'static str,
    idx: usize,
    now: Timestamp,
) -> LaneSpec {
    let fleet_id = mint_id();
    let turn_id = mint_id();
    let mut conn = database.acquire().await.expect("seed connection");
    FleetSeed::new(
        &fleet_id,
        workspace,
        tenant,
        afd_state::FleetStatus::Active.as_str(),
    )
    .name(&format!("skip-locked-{tag}-{idx}"))
    .at(now)
    .insert(&mut *conn)
    .await
    .expect("seed fleet");
    sqlx::query("UPDATE fleet.fleets SET required_tags = ARRAY[$2::text] WHERE id = $1")
        .bind(&fleet_id)
        .bind(tag)
        .execute(&mut *conn)
        .await
        .expect("set required_tags");
    sqlx::query(
        "INSERT INTO loops.active_turns \
         (id, thread_id, fleet_id, workspace_id, actor, kind, status, request_json, \
          created_at, updated_at) \
         VALUES ($1, $2, $2, $3, 'steer:api', 'chat', $4, '{\"message\":\"work\"}'::jsonb, $5, $5)",
    )
    .bind(&turn_id)
    .bind(&fleet_id)
    .bind(workspace)
    .bind(af_core::turn::status::QUEUED)
    .bind(now.to_sqlx())
    .execute(&mut *conn)
    .await
    .expect("seed inbox row");
    sqlx::query("UPDATE loops.threads SET ready_at = $2 WHERE id = $1")
        .bind(&fleet_id)
        .bind(now.to_sqlx())
        .execute(&mut *conn)
        .await
        .expect("mark lane ready");
    LaneSpec { fleet_id, tag }
}

async fn seed_world(
    database: &afd_db::Db,
    now: Timestamp,
) -> (
    Uuid7,
    Uuid7,
    BTreeMap<Uuid7, &'static str>,
    Vec<(Uuid7, &'static str)>,
    Vec<(Uuid7, &'static str)>,
) {
    let (tenant, workspace) = (mint_id(), mint_id());
    let mut conn = database.acquire().await.expect("world connection");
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
    drop(conn);

    let mut lanes = BTreeMap::new();
    for tag in TAGS {
        for idx in 0..LANES_PER_TAG {
            let spec = seed_tagged_lane(database, &tenant, &workspace, tag, idx, now).await;
            lanes.insert(spec.fleet_id, spec.tag);
        }
    }
    let runners = Runners::new(database.clone(), Entropy::new());
    let mut replica_a = Vec::with_capacity(ASSIGNERS_PER_REPLICA);
    let mut replica_b = Vec::with_capacity(ASSIGNERS_PER_REPLICA);
    for (idx, tag) in TAGS.iter().enumerate() {
        replica_a.push((
            seed_runner(&runners, &format!("replica-a-{idx}"), tag, now).await,
            *tag,
        ));
        replica_b.push((
            seed_runner(&runners, &format!("replica-b-{idx}"), tag, now).await,
            *tag,
        ));
    }
    (tenant, workspace, lanes, replica_a, replica_b)
}

async fn db_rollbacks(database: &afd_db::Db) -> i64 {
    let mut conn = database.acquire().await.expect("stat connection");
    sqlx::query_scalar(
        "SELECT xact_rollback FROM pg_stat_database WHERE datname = current_database()",
    )
    .fetch_one(&mut *conn)
    .await
    .expect("read xact_rollback")
}

async fn drain_assigner(
    runs: Runs,
    runner_id: Uuid7,
    tag: &'static str,
    barrier: Arc<Barrier>,
) -> Vec<(Uuid7, &'static str)> {
    barrier.wait().await;
    let mut claimed = Vec::new();
    while let Some(acquired) = runs
        .select(&runner_id, &[])
        .await
        .expect("skip-locked claim must succeed without errors")
    {
        claimed.push((acquired.fleet_id, tag));
    }
    claimed
}

async fn verify_tag_affinity_never_strands(
    database: &afd_db::Db,
    replica_a: &Runs,
    replica_b: &Runs,
    tenant: &Uuid7,
    workspace: &Uuid7,
    now: Timestamp,
) {
    let runners = Runners::new(database.clone(), Entropy::new());
    let wrong_runner = seed_runner(&runners, "cpu-only-host", "cpu-only", now).await;
    let right_runner = seed_runner(&runners, "gpu-only-host", "gpu-only", now).await;
    let mut expected = BTreeSet::new();
    for idx in 0..4 {
        let spec = seed_tagged_lane(database, tenant, workspace, "gpu-only", idx, now).await;
        expected.insert(spec.fleet_id);
    }
    assert!(
        replica_a
            .select(&wrong_runner, &[])
            .await
            .expect("mismatched runner poll")
            .is_none(),
        "mismatched runner must not claim tagged lane"
    );
    let mut claimed = BTreeSet::new();
    while let Some(acquired) = replica_b
        .select(&right_runner, &[])
        .await
        .expect("matching replica B claim")
    {
        assert!(claimed.insert(acquired.fleet_id), "duplicate claim");
    }
    assert_eq!(claimed, expected, "all tagged lanes claimed on replica B");
}

async fn open_isolated_pair() -> (TestDatabase, afd_db::Db, afd_db::Db) {
    let lane = TestDatabase::create().await;
    let migrator = lane.open(DbRole::Migrator, &[]).await;
    afd_db::Migrator::new()
        .run(&migrator)
        .await
        .expect("migrate isolated database");
    migrator.close().await;
    let db_a = lane.open(DbRole::Api, &[]).await;
    let db_b = lane.open(DbRole::Api, &[]).await;
    (lane, db_a, db_b)
}

async fn collect_claims(
    handles: Vec<tokio::task::JoinHandle<Vec<(Uuid7, &'static str)>>>,
    expected_tags: &BTreeMap<Uuid7, &'static str>,
) -> (BTreeMap<Uuid7, &'static str>, usize) {
    let mut claimed = BTreeMap::new();
    let mut claim_txs = 0usize;
    for handle in handles {
        for (fleet_id, runner_tag) in handle.await.expect("assigner task") {
            claim_txs += 1;
            let expected = expected_tags.get(&fleet_id).expect("known seeded lane");
            assert_eq!(
                *expected, runner_tag,
                "tag affinity violated for {fleet_id}"
            );
            assert!(
                claimed.insert(fleet_id, runner_tag).is_none(),
                "lane claimed twice across replicas"
            );
        }
    }
    (claimed, claim_txs)
}

#[tokio::test]
async fn test_integration_skip_locked_lane_scheduler_disjoint_across_replicas() {
    let (lane, db_a, db_b) = open_isolated_pair().await;
    let now = clock::now();
    let (tenant, workspace, expected_tags, runners_a, runners_b) = seed_world(&db_a, now).await;
    let runs_a = Runs::new(
        db_a.clone(),
        afd_bus::test_util::unreachable(),
        Entropy::new(),
    );
    let runs_b = Runs::new(
        db_b.clone(),
        afd_bus::test_util::unreachable(),
        Entropy::new(),
    );

    let rollbacks_before = db_rollbacks(&db_a).await;
    let barrier = Arc::new(Barrier::new(ASSIGNERS_PER_REPLICA * 2));
    let mut handles = Vec::with_capacity(ASSIGNERS_PER_REPLICA * 2);
    for (runs, runners) in [(&runs_a, runners_a), (&runs_b, runners_b)] {
        for (runner_id, tag) in runners {
            handles.push(tokio::spawn(drain_assigner(
                runs.clone(),
                runner_id,
                tag,
                Arc::clone(&barrier),
            )));
        }
    }

    let (claimed, claim_txs) = collect_claims(handles, &expected_tags).await;
    assert_eq!(
        claim_txs, TOTAL_LANES,
        "64 lanes claimed in 64 transactions"
    );
    assert_eq!(claimed.len(), TOTAL_LANES, "zero stranded lanes");
    assert_eq!(
        db_rollbacks(&db_a).await - rollbacks_before,
        0,
        "zero transaction rollbacks during concurrent SKIP LOCKED scheduling"
    );

    verify_tag_affinity_never_strands(&db_a, &runs_a, &runs_b, &tenant, &workspace, now).await;
    db_a.close().await;
    db_b.close().await;
    lane.cleanup().await;
}
