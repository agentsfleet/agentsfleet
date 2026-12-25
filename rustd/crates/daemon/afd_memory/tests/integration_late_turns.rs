//! Turns saved long after they settled: what they may no longer change, and
//! what they may no longer share.
#![expect(
    clippy::expect_used,
    reason = "integration suite fails loudly on unmet preconditions"
)]

use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_secrets::Scrub;
use afd_api_wire::fleet::MemoryAccessRequest;
use afd_db::test_util::mint_id;
use afd_memory::backend::hybrid::PgHybridBackend;
use afd_memory::backend::{MemoryBackend as _, MemoryScope, ScrubbedTurn};
use serde_json::json;

use crate::integration_hybrid::INGEST_QUEUE_LOCK;
use crate::provider::{Account, LEARNED, OUTDATED, backend, date_facts, job, queued, queued_as};
use crate::workspace::{Grants, Workspace};

fn scope(ws: &Workspace, fleet: &Uuid7) -> MemoryScope {
    MemoryScope {
        workspace_id: ws.id.clone(),
        fleet_id: fleet.clone(),
        include_shared: false,
    }
}

/// What `fleet` knows about staging.
async fn known(backend: &Arc<PgHybridBackend>, scope: &MemoryScope) -> Vec<String> {
    let hits = backend
        .search(scope, "staging", 5, Duration::from_secs(2))
        .await
        .expect("recall");
    hits.into_iter().map(|hit| hit.content).collect()
}

// Value: protects=a turn saved late does not undo what the fleet learned while
// it waited; fails_when=the old turn's change is written over a newer fact;
// seam=the ingest worker, the queue's own times and the fact in Postgres.
#[tokio::test(flavor = "multi_thread")]
async fn integration_a_turn_saved_late_does_not_overwrite_a_newer_fact() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("late-lark", Grants::default()).await;
    let account = Account::funded();
    let backend = backend(&ws, &account).await;
    let scope = scope(&ws, &fleet);
    let now = af_core::clock::now();
    let hour_ago = af_core::clock::before(now, Duration::from_hours(1));
    let (late, worker) = queued(&ws, &fleet, &backend, hour_ago).await;
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    let newer = ScrubbedTurn::scrub(mint_id(), &scrub, LEARNED.into(), String::new(), false);
    backend
        .ingest_turn(&scope, &newer, Duration::from_secs(5))
        .await
        .expect("the newer turn is saved first");

    let rewrite = json!({"op": "UPDATE", "id": 0, "text": OUTDATED});
    *account.asks.lock().expect("fixture mutex is unpoisoned") = Some(rewrite);
    assert_eq!(worker.process_once(now).await.expect("a drain"), 1);

    assert!(job(&ws, &late).await.saved);
    assert_eq!(known(&backend, &scope).await, [LEARNED]);
    ws.cleanup().await;
}

// Value: protects=a fact a newer turn wrote while this one was with the model
// is neither changed nor removed; fails_when=either statement writes without
// comparing dates; seam=the write itself, behind the check made at read time.
#[tokio::test(flavor = "multi_thread")]
async fn integration_a_fact_written_during_the_model_call_is_left_alone() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("racing-raven", Grants::default()).await;
    let account = Account::funded();
    let backend = backend(&ws, &account).await;
    let scope = scope(&ws, &fleet);
    let now = af_core::clock::now();
    let long_ago = af_core::clock::before(now, Duration::from_hours(2));
    let hour_ago = af_core::clock::before(now, Duration::from_hours(1));
    let (first, worker) = queued(&ws, &fleet, &backend, long_ago).await;
    assert_eq!(worker.process_once(now).await.expect("a drain"), 1);
    assert!(job(&ws, &first).await.saved);
    *account.newer.lock().await = Some((ws.database.clone(), fleet.clone()));

    for change in [
        json!({"op": "UPDATE", "id": 0, "text": OUTDATED}),
        json!({"op": "DELETE", "id": 0}),
    ] {
        date_facts(&ws.database, &fleet, long_ago).await;
        *account.asks.lock().expect("fixture mutex is unpoisoned") = Some(change.clone());
        let (late, _) = queued(&ws, &fleet, &backend, hour_ago).await;

        assert_eq!(worker.process_once(now).await.expect("a drain"), 1);

        assert!(job(&ws, &late).await.saved, "{change}");
        assert_eq!(known(&backend, &scope).await, [LEARNED], "{change}");
    }
    ws.cleanup().await;
}

/// Whether any fact of `fleet` is shared with its workspace; none when it
/// holds no fact.
async fn shares(ws: &Workspace, fleet: &Uuid7) -> Option<bool> {
    let mut connection = ws.database.acquire().await.expect("a connection");
    let mut tx = sqlx::Connection::begin(&mut *connection)
        .await
        .expect("begin");
    sqlx::query("SET LOCAL ROLE memory_runtime")
        .execute(&mut *tx)
        .await
        .expect("the memory role");
    sqlx::query_scalar("SELECT bool_or(workspace_visible) FROM memory.entries WHERE fleet_id = $1")
        .bind(fleet)
        .fetch_one(&mut *tx)
        .await
        .expect("the fleet's facts")
}

// Value: protects=turning sharing off holds for turns already queued;
// fails_when=a turn queued under the grant still writes facts other fleets
// read; seam=the grant read again when the turn is saved.
#[tokio::test(flavor = "multi_thread")]
async fn integration_a_queued_turn_is_not_shared_once_its_grant_is_withdrawn() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let ws = Workspace::create().await;
    let account = Account::funded();
    let backend = backend(&ws, &account).await;
    let publishing = Grants {
        read: false,
        publish: true,
    };
    let now = af_core::clock::now();
    for (name, withdrawn) in [("sharing-swan", false), ("private-plover", true)] {
        let fleet = ws.fleet(name, publishing).await;
        let (turn, worker) = queued_as(&ws, &fleet, &backend, (now, true)).await;
        if withdrawn {
            let off = MemoryAccessRequest {
                read: None,
                publish: Some(false),
            };
            ws.memories
                .set_access(&ws.id, &fleet, off)
                .await
                .expect("the grant is withdrawn");
        }

        assert_eq!(worker.process_once(now).await.expect("a drain"), 1);

        assert!(job(&ws, &turn).await.saved, "{name}");
        assert_eq!(shares(&ws, &fleet).await, Some(!withdrawn), "{name}");
    }
    ws.cleanup().await;
}
