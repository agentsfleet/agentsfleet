//! Live Postgres `pg_stat_statements` proofs for `Memories::recall` PG fallback
//! short-circuiting and filtered shared writer-name resolution.
#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "integration tests fail loudly on unmet preconditions"
)]

use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_wire::memory::{PINNED_CATEGORY, Visibility};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{Window, counted_database};
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id};
use afd_memory::Memories;
use afd_memory::backend::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn};
use async_trait::async_trait;
use jiff::Timestamp;

use crate::workspace::{Grants, delta};

const AT: Timestamp = Timestamp::constant(1_765_000_000, 0);

#[derive(Debug)]
struct ScriptedHits(Vec<MemoryHit>);

#[async_trait]
impl MemoryBackend for ScriptedHits {
    fn name(&self) -> &'static str {
        "scripted_hits"
    }
    async fn search(
        &self,
        _scope: &MemoryScope,
        _query: &str,
        _limit: usize,
        _timeout: Duration,
    ) -> Result<Vec<MemoryHit>, BackendError> {
        Ok(self.0.clone())
    }
    async fn ingest_turn(
        &self,
        _scope: &MemoryScope,
        _turn: &ScrubbedTurn,
        _timeout: Duration,
    ) -> Result<(), BackendError> {
        Ok(())
    }
    async fn purge_fleet(&self, _ws: &Uuid7, _fleet: &Uuid7) -> Result<(), BackendError> {
        Ok(())
    }
    async fn purge_workspace(&self, _ws: &Uuid7) -> Result<(), BackendError> {
        Ok(())
    }
}

struct CountedRecallWorkspace {
    lane: TestDatabase,
    owner: Db,
    database: Db,
    reader: Uuid7,
    writer: Uuid7,
    private_reader: Uuid7,
}

impl CountedRecallWorkspace {
    async fn create() -> Self {
        let (lane, owner) = counted_database().await;
        let database = lane.open(DbRole::Api, &[]).await;
        let (tenant, ws_id) = (mint_id(), mint_id());
        let mut conn = database.acquire().await.expect("api conn");
        TenantSeed::new(&tenant)
            .insert(&mut *conn)
            .await
            .expect("seed tenant");
        WorkspaceSeed::new(&ws_id, &tenant)
            .insert(&mut *conn)
            .await
            .expect("seed workspace");
        drop(conn);

        let reader = seed_fleet(
            &database,
            &ws_id,
            &tenant,
            "recall-reader",
            Grants {
                read: true,
                publish: false,
            },
        )
        .await;
        let writer = seed_fleet(
            &database,
            &ws_id,
            &tenant,
            "recall-writer",
            Grants {
                read: false,
                publish: true,
            },
        )
        .await;
        let private_reader = seed_fleet(
            &database,
            &ws_id,
            &tenant,
            "recall-private",
            Grants::default(),
        )
        .await;
        for i in 0..8 {
            seed_fleet(
                &database,
                &ws_id,
                &tenant,
                &format!("unrelated-{i}"),
                Grants::default(),
            )
            .await;
        }
        seed_entries(&database, &reader, &writer).await;
        Self {
            lane,
            owner,
            database,
            reader,
            writer,
            private_reader,
        }
    }

    fn with_hits(&self, hits: Vec<MemoryHit>) -> Memories {
        Memories::new(self.database.clone(), Entropy::new())
            .with_backend(Arc::new(ScriptedHits(hits)), Duration::from_secs(2))
    }

    async fn cleanup(self) {
        self.database.close().await;
        self.owner.close().await;
        self.lane.cleanup().await;
    }
}

async fn seed_fleet(db: &Db, ws: &Uuid7, tenant: &Uuid7, name: &str, grants: Grants) -> Uuid7 {
    let fleet = mint_id();
    FleetSeed::new(&fleet, ws, tenant, "active")
        .name(name)
        .memory(grants.read, grants.publish)
        .insert(&mut *db.acquire().await.expect("api conn"))
        .await
        .expect("seed fleet");
    fleet
}

async fn seed_entries(db: &Db, reader: &Uuid7, writer: &Uuid7) {
    let memories = Memories::new(db.clone(), Entropy::new());
    memories
        .capture(
            reader,
            &[
                delta("deploy-pg-own-1", PINNED_CATEGORY, Visibility::Fleet),
                delta("deploy-pg-own-2", PINNED_CATEGORY, Visibility::Fleet),
            ],
            AT,
        )
        .await
        .expect("capture own");
    memories
        .capture(
            writer,
            &[
                delta("deploy-pg-sh-1", PINNED_CATEGORY, Visibility::Workspace),
                delta("deploy-pg-sh-2", PINNED_CATEGORY, Visibility::Workspace),
            ],
            AT,
        )
        .await
        .expect("capture shared");
}

fn hit(id: &str, content: &str, writer: &Uuid7, shared: bool) -> MemoryHit {
    MemoryHit {
        id: id.into(),
        content: content.into(),
        score: 1.0,
        writer_fleet_id: Some(writer.as_str().to_owned()),
        shared,
    }
}

async fn recall_counted(
    ws: &CountedRecallWorkspace,
    fleet: &Uuid7,
    hits: Vec<MemoryHit>,
    expected_pg_entries: u64,
    expected_name_lookups: u64,
) -> af_wire::memory::MemoryRecallResponse<'static> {
    let window = Window::open(&ws.owner).await;
    let res = ws
        .with_hits(hits)
        .recall(fleet, "deploy", 1)
        .await
        .expect("recall succeeds");
    let obs = window.close().await;
    assert_eq!(
        obs.calls_containing("memory.entries"),
        expected_pg_entries,
        "{:?}",
        obs.statements()
    );
    assert_eq!(
        obs.calls_containing("id = ANY"),
        expected_name_lookups,
        "{:?}",
        obs.statements()
    );
    res
}

#[tokio::test(flavor = "multi_thread")]
async fn test_integration_recall_partial_buckets_only_run_needed_pg_queries() {
    let ws = CountedRecallWorkspace::create().await;

    // 1. Own satisfied by backend, shared filled from PG (unified SEARCH + filtered ANY).
    let r1 = recall_counted(
        &ws,
        &ws.reader,
        vec![hit("b-own", "backend own", &ws.reader, false)],
        1,
        1,
    )
    .await;
    assert_eq!((r1.memory.len(), r1.shared.len()), (1, 1));
    assert_eq!(r1.memory[0].content, "backend own");
    assert_eq!(r1.shared[0].writer_fleet_name, "recall-writer");

    // 2. Shared satisfied by backend, own filled from PG (unified SEARCH with reads = false).
    let r2 = recall_counted(
        &ws,
        &ws.reader,
        vec![hit("b-sh", "backend shared", &ws.writer, true)],
        1,
        1,
    )
    .await;
    assert_eq!((r2.memory.len(), r2.shared.len()), (1, 1));
    assert!(r2.memory[0].content.contains("deploy-pg-own"));
    assert_eq!(r2.shared[0].writer_fleet_name, "recall-writer");

    ws.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_integration_recall_short_circuits_pg_when_backend_fills_limits() {
    let ws = CountedRecallWorkspace::create().await;

    // 3. Both buckets satisfied by backend -> 0 PG memory.entries fallback queries.
    let both = vec![
        hit("b-own", "backend own", &ws.reader, false),
        hit("b-sh", "backend shared", &ws.writer, true),
    ];
    let r3 = recall_counted(&ws, &ws.reader, both, 0, 1).await;
    assert_eq!((r3.memory.len(), r3.shared.len()), (1, 1));

    // 4. Private reader satisfied by backend -> 0 PG fallback and 0 fleet name lookups.
    let r4 = recall_counted(
        &ws,
        &ws.private_reader,
        vec![hit("b-own", "backend own", &ws.private_reader, false)],
        0,
        0,
    )
    .await;
    assert_eq!((r4.memory.len(), r4.shared.len()), (1, 0));

    ws.cleanup().await;
}
