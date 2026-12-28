//! Live Postgres `pg_stat_statements`, `pg_prepared_statements`, and per-pool
//! `Db::acquires()` proofs for memory role-switch, ingest, and search round-trip budgets:
//! 1. Batched `BEGIN; SET LOCAL ROLE memory_runtime` (and `hnsw.iterative_scan`)
//!    with zero separate prepared `SET LOCAL` statements;
//! 2. Folded `IngestWorker` empty-wake (`claim` + `next_due`) and post-ingest
//!    (`complete` + `claim`/`next_due`) transactions without stranding jobs on
//!    `BATCH_LIMIT` or mid-drain cancellation;
//! 3. Unified `PgStore::search` (`UNION ALL` in one statement).
#![expect(
    clippy::expect_used,
    clippy::disallowed_methods,
    reason = "integration cost proofs drive loopback stub and fail loudly on unmet preconditions"
)]

use std::borrow::Cow;
use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_wire::memory::{MemoryDelta, PINNED_CATEGORY, Visibility};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{Window, counted_database, transactions_begun};
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_memory::{Memories, Owner, PgStore};
use jiff::Timestamp;

#[path = "round_trip_cost/cancel.rs"]
mod cancel;
#[path = "round_trip_cost/hybrid.rs"]
mod hybrid;
#[path = "round_trip_cost/ingest.rs"]
mod ingest;

const AT: Timestamp = Timestamp::constant(1_766_000_000, 0);

struct CountedFixture {
    lane: TestDatabase,
    owner: Db,
    seed_api: Db,
    workspace_id: Uuid7,
    reader_id: Uuid7,
    writer_id: Uuid7,
}

impl CountedFixture {
    async fn create() -> Self {
        let (lane, owner) = counted_database().await;
        let seed_api = lane.open(DbRole::Api, &[]).await;
        let (tenant_id, workspace_id, reader_id, writer_id) =
            (mint_id(), mint_id(), mint_id(), mint_id());
        let mut conn = owner.acquire().await.expect("owner conn");
        TenantSeed::new(&tenant_id)
            .insert(&mut *conn)
            .await
            .expect("seed tenant");
        WorkspaceSeed::new(&workspace_id, &tenant_id)
            .insert(&mut *conn)
            .await
            .expect("seed workspace");
        FleetSeed::new(&reader_id, &workspace_id, &tenant_id, "active")
            .name("cost-reader")
            .memory(true, false)
            .insert(&mut *conn)
            .await
            .expect("seed reader fleet");
        FleetSeed::new(&writer_id, &workspace_id, &tenant_id, "active")
            .name("cost-writer")
            .memory(false, true)
            .insert(&mut *conn)
            .await
            .expect("seed writer fleet");
        drop(conn);
        Self {
            lane,
            owner,
            seed_api,
            workspace_id,
            reader_id,
            writer_id,
        }
    }

    async fn open_single_api_pool(&self) -> Db {
        self.lane
            .open(
                DbRole::Api,
                &[
                    ("DATABASE_POOL_SIZE_API", "1"),
                    ("DATABASE_MIN_POOL_SIZE_API", "1"),
                ],
            )
            .await
    }

    async fn cleanup(self) {
        self.seed_api.close().await;
        self.owner.close().await;
        self.lane.cleanup().await;
    }
}

async fn prepared_statements(db: &Db) -> Vec<String> {
    let mut conn = db.acquire().await.expect("probe conn");
    sqlx::query_scalar("SELECT statement FROM pg_prepared_statements")
        .persistent(false)
        .fetch_all(&mut *conn)
        .await
        .expect("pg_prepared_statements")
}

fn assert_no_prepared_set_local(prepared: &[String]) {
    assert!(
        !prepared.iter().any(|s| s.contains("SET LOCAL ROLE")),
        "SET LOCAL ROLE must be batched on BEGIN, not prepared separately: {prepared:?}"
    );
    assert!(
        !prepared.iter().any(|s| s.contains("hnsw.iterative_scan")),
        "SET LOCAL hnsw.iterative_scan must be batched on BEGIN, not prepared separately: {prepared:?}"
    );
}

async fn seed_delta(
    memories: &Memories,
    fleet: &Uuid7,
    key: &str,
    content: &str,
    visibility: Visibility,
    offset_secs: u64,
) {
    let entry = MemoryDelta {
        key: Cow::Borrowed(key),
        content: Cow::Borrowed(content),
        category: Cow::Borrowed(PINNED_CATEGORY),
        visibility,
    };
    let at = af_core::clock::after(AT, Duration::from_secs(offset_secs));
    memories
        .capture(fleet, &[entry], at)
        .await
        .expect("seed delta");
}

async fn seed_fleet_entries(
    seeder: &Memories,
    fleet: &Uuid7,
    rows: &[(&str, &str, Visibility, u64)],
) {
    for &(key, content, visibility, offset) in rows {
        seed_delta(seeder, fleet, key, content, visibility, offset).await;
    }
}

async fn seed_search_entries(fixture: &CountedFixture) {
    let seeder = Memories::new(fixture.seed_api.clone(), Entropy::new());
    // Own entries: key-match is oldest so ordering proves key_match DESC precedes updated_at DESC.
    seed_fleet_entries(
        &seeder,
        &fixture.reader_id,
        &[
            ("deploy_own_key", "unrelated body", Visibility::Fleet, 0),
            ("own_old", "deploy early", Visibility::Fleet, 1),
            ("own_new", "deploy late", Visibility::Fleet, 2),
        ],
    )
    .await;
    // Shared entries + one private entry on writer (must never appear).
    seed_fleet_entries(
        &seeder,
        &fixture.writer_id,
        &[
            (
                "deploy_shared_key",
                "unrelated shared body",
                Visibility::Workspace,
                0,
            ),
            (
                "shared_old",
                "deploy shared early",
                Visibility::Workspace,
                1,
            ),
            ("shared_new", "deploy shared late", Visibility::Workspace, 2),
            (
                "deploy_private_writer",
                "deploy secret",
                Visibility::Fleet,
                3,
            ),
        ],
    )
    .await;
}

async fn assert_counted_search(
    fixture: &CountedFixture,
    api: &Db,
    reads: bool,
    expected_keys: &[&str],
) {
    let store = PgStore::new(api.clone(), Entropy::new());
    let owner = Owner {
        workspace: &fixture.workspace_id,
        fleet: &fixture.reader_id,
    };
    let acq_before = api.acquires();
    let begun_before = transactions_begun(&fixture.owner).await;
    let window = Window::open(&fixture.owner).await;
    let rows = store
        .search(owner, reads, "deploy", 2)
        .await
        .expect("unified search");
    let obs = window.close().await;
    let begun = transactions_begun(&fixture.owner).await - begun_before;
    let acquires = api.acquires() - acq_before;

    let keys: Vec<&str> = rows.iter().map(|r| r.key.as_str()).collect();
    assert_eq!(keys, expected_keys);
    assert_eq!(acquires, 1, "PgStore::search acquires once");
    assert_eq!(begun, 1, "PgStore::search opens one transaction");
    assert_eq!(
        obs.calls_containing("memory.entries"),
        1,
        "PgStore::search(reads={reads}) runs 1 UNION ALL query: {:?}",
        obs.statements()
    );
    assert_no_prepared_set_local(&prepared_statements(api).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_integration_pg_store_search_unified_query_ordering_and_batched_role() {
    let fixture = CountedFixture::create().await;
    seed_search_entries(&fixture).await;
    let api = fixture.open_single_api_pool().await;

    assert_counted_search(
        &fixture,
        &api,
        true,
        &[
            "deploy_own_key",
            "own_new",
            "deploy_shared_key",
            "shared_new",
        ],
    )
    .await;
    assert_counted_search(&fixture, &api, false, &["deploy_own_key", "own_new"]).await;

    api.close().await;
    fixture.cleanup().await;
}
