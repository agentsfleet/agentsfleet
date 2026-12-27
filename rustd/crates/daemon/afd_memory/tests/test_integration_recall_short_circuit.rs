//! Live Postgres coverage for `Memories::recall` PG fallback short-circuiting
//! and filtered shared writer-name resolution.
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
use afd_memory::Memories;
use afd_memory::backend::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn};
use async_trait::async_trait;
use jiff::Timestamp;

use crate::workspace::{Grants, Workspace, delta};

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

fn hit(id: &str, content: &str, writer: &Uuid7, shared: bool) -> MemoryHit {
    MemoryHit {
        id: id.into(),
        content: content.into(),
        score: 1.0,
        writer_fleet_id: Some(writer.as_str().to_owned()),
        shared,
    }
}

fn with_hits(ws: &Workspace, hits: Vec<MemoryHit>) -> Memories {
    Memories::new(ws.database.clone(), Entropy::new())
        .with_backend(Arc::new(ScriptedHits(hits)), Duration::from_secs(2))
}

async fn seed_recall_workspace() -> (Workspace, Uuid7, Uuid7, Uuid7) {
    let ws = Workspace::create().await;
    let reader = ws
        .fleet(
            "recall-reader",
            Grants {
                read: true,
                publish: false,
            },
        )
        .await;
    let writer = ws
        .fleet(
            "recall-writer",
            Grants {
                read: false,
                publish: true,
            },
        )
        .await;
    let private_reader = ws.fleet("recall-private", Grants::default()).await;
    for i in 0..8 {
        let _ = ws.fleet(&format!("unrelated-{i}"), Grants::default()).await;
    }
    ws.memories
        .capture(
            &reader,
            &[
                delta("deploy-pg-own-1", PINNED_CATEGORY, Visibility::Fleet),
                delta("deploy-pg-own-2", PINNED_CATEGORY, Visibility::Fleet),
            ],
            AT,
        )
        .await
        .expect("capture own");
    ws.memories
        .capture(
            &writer,
            &[
                delta("deploy-pg-sh-1", PINNED_CATEGORY, Visibility::Workspace),
                delta("deploy-pg-sh-2", PINNED_CATEGORY, Visibility::Workspace),
            ],
            AT,
        )
        .await
        .expect("capture shared");
    (ws, reader, writer, private_reader)
}

#[tokio::test(flavor = "multi_thread")]
async fn test_integration_recall_short_circuits_and_preserves_bucket_semantics() {
    let (ws, reader, writer, private_reader) = seed_recall_workspace().await;

    // 1. Own satisfied by backend, shared filled from PG with filtered writer lookup.
    let r1 = with_hits(&ws, vec![hit("b-own", "backend own", &reader, false)])
        .recall(&reader, "deploy", 1)
        .await
        .expect("own satisfied, shared from pg");
    assert_eq!(r1.memory.len(), 1);
    assert_eq!(r1.memory[0].content, "backend own");
    assert_eq!(r1.shared.len(), 1);
    assert_eq!(r1.shared[0].writer_fleet_name, "recall-writer");

    // 2. Shared satisfied by backend, own filled from PG without shared fallback.
    let r2 = with_hits(&ws, vec![hit("b-sh", "backend shared", &writer, true)])
        .recall(&reader, "deploy", 1)
        .await
        .expect("shared satisfied, own from pg");
    assert_eq!(r2.memory.len(), 1);
    assert!(r2.memory[0].content.contains("deploy-pg-own"));
    assert_eq!(r2.shared.len(), 1);
    assert_eq!(r2.shared[0].content, "backend shared");
    assert_eq!(r2.shared[0].writer_fleet_name, "recall-writer");

    // 3. Both buckets satisfied by backend -> skips PG fallback completely.
    let both = vec![
        hit("b-own", "backend own", &reader, false),
        hit("b-sh", "backend shared", &writer, true),
    ];
    let r3 = with_hits(&ws, both)
        .recall(&reader, "deploy", 1)
        .await
        .expect("both satisfied");
    assert_eq!((r3.memory.len(), r3.shared.len()), (1, 1));

    // 4. Private reader satisfied by backend -> skips PG fallback and returns no shared.
    let r4 = with_hits(
        &ws,
        vec![hit("b-own", "backend own", &private_reader, false)],
    )
    .recall(&private_reader, "deploy", 1)
    .await
    .expect("private satisfied");
    assert_eq!(r4.memory.len(), 1);
    assert_eq!(r4.shared.len(), 0);

    ws.cleanup().await;
}
