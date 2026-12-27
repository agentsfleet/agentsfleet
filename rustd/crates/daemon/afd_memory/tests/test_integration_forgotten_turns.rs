//! A fact forgotten while a turn that taught it waits to be saved, or is being
//! saved, stays forgotten; and a wrong embedding model costs no turn.
#![expect(
    clippy::expect_used,
    reason = "integration suite fails loudly on unmet preconditions"
)]

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use af_core::id::Uuid7;
use af_core::test_util::trace::Capture;
use af_secrets::Scrub;
use af_wire::memory::{MemoryDelta, Visibility};
use afd_db::test_util::mint_id;
use afd_memory::Memories;
use afd_memory::backend::{MemoryBackend as _, MemoryScope, ScrubbedTurn};
use serde_json::json;
use tokio::sync::Barrier;

use crate::provider::{Account, LEARNED, backend, job, queued, queued_as};
use crate::test_integration_hybrid::INGEST_QUEUE_LOCK;
use crate::workspace::{Grants, Workspace};

/// The key the fleet keeps [`LEARNED`] under.
const KEY: &str = "staging_region";

/// What `fleet` knows, by content.
async fn known(ws: &Workspace, fleet: &Uuid7) -> Vec<String> {
    let loaded = ws.memories.load(fleet).await.expect("a load");
    loaded
        .memory
        .into_iter()
        .map(|entry| entry.content.into_owned())
        .collect()
}

/// A fleet that already keeps [`LEARNED`], and a turn of an hour ago that
/// teaches it again.
async fn taught(ws: &Workspace, name: &str) -> Uuid7 {
    let fleet = ws.fleet(name, Grants::default()).await;
    let entry = MemoryDelta {
        key: Cow::Borrowed(KEY),
        content: Cow::Borrowed(LEARNED),
        category: Cow::Borrowed("rules"),
        visibility: Visibility::Fleet,
    };
    let now = af_core::clock::now();
    ws.memories
        .capture(&fleet, &[entry], now)
        .await
        .expect("the fleet keeps the fact");
    fleet
}

// Value: protects=what a person forgets stays forgotten, although a turn that
// says it is saved later; fails_when=the late save adds it again; seam=the
// person's forget, the queued turn, the worker and the prompt its model reads,
// with the fact forgotten while the turn waits and while it is being saved.
#[tokio::test(flavor = "multi_thread")]
async fn test_integration_a_forgotten_fact_is_not_brought_back_by_a_turn_saved_later() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let ws = Workspace::create().await;
    let now = af_core::clock::now();
    let hour_ago = af_core::clock::before(now, Duration::from_hours(1));
    for (name, while_saving) in [("waiting-wren", false), ("saving-swift", true)] {
        let account = Account::funded();
        // Even a fresh answer can ignore the instruction to leave this fact out.
        *account.asks.lock().expect("fixture mutex is unpoisoned") =
            Some(json!({ "op": "ADD", "text": LEARNED }));
        let backend = backend(&ws, &account).await;
        let fleet = taught(&ws, name).await;
        let (turn, worker) = queued(&ws, &fleet, &backend, hour_ago).await;
        let memories = Memories::new(ws.database.clone(), af_crypto::entropy::Entropy::new());
        if while_saving {
            let whose = [ws.id.clone(), fleet.clone()];
            *account.forgets.lock().await = Some((memories, whose, KEY));
        } else {
            let forgotten = memories.forget(&ws.id, &fleet, KEY).await;
            forgotten.expect("the entry is forgotten");
        }

        let saves = worker.process_once(now).await.expect("a drain");

        assert_eq!(saves, if while_saving { 2 } else { 1 }, "{name}");
        assert!(job(&ws, &turn).await.saved, "{name}");
        assert_eq!(known(&ws, &fleet).await, Vec::<String>::new(), "{name}");
    }
    ws.cleanup().await;
}

// Value: protects=forget takes effect before a retry can repair a stale ADD;
// fails_when=an old claim commits a new fact key; seam=the live memory window
// while the second reconciliation is blocked, unavailable, and then a no-op.
#[tokio::test(flavor = "multi_thread")]
async fn test_integration_a_forgotten_fact_stays_absent_while_the_retry_cannot_save() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let ws = Workspace::create().await;
    let fleet = taught(&ws, "quiet-quail").await;
    let now = af_core::clock::now();
    let hour_ago = af_core::clock::before(now, Duration::from_hours(1));
    let account = Account::funded();
    let backend = backend(&ws, &account).await;
    let (turn, worker) = queued_as(&ws, &fleet, &backend, (hour_ago, true)).await;
    let memories = Memories::new(ws.database.clone(), af_crypto::entropy::Entropy::new());
    *account.forgets.lock().await = Some((memories, [ws.id.clone(), fleet.clone()], KEY));
    let pause = Arc::new(Barrier::new(2));
    *account.pause_retry.lock().await = Some(Arc::clone(&pause));
    let metrics = af_observability::test_util::Capture::install();
    let saved_at = || metrics.gauge("agentsfleet_memory_last_save_seconds", &[]);
    let before = saved_at();

    let inspect = async {
        tokio::time::timeout(Duration::from_secs(10), pause.wait())
            .await
            .expect("the second prompt carries the deletion");
        assert!(
            known(&ws, &fleet).await.is_empty(),
            "before the retry replies"
        );
        assert_eq!(
            saved_at(),
            before,
            "a rolled-back save cannot clear an alert"
        );
        account.is_down.store(true, Ordering::SeqCst);
        pause.wait().await;
    };
    let claim_at = af_core::clock::after(now, Duration::from_mins(5));
    let (saves, ()) = tokio::join!(worker.process_once(claim_at), inspect);
    assert_eq!(saves.expect("a drain"), 2);
    let pending = job(&ws, &turn).await;
    assert!(pending.waits_after(1));
    assert!(known(&ws, &fleet).await.is_empty(), "during the outage");
    assert_eq!(saved_at(), before);

    account.is_down.store(false, Ordering::SeqCst);
    let later = pending.next_attempt_at.to_jiff();
    assert_eq!(worker.process_once(later).await.expect("a drain"), 1);
    assert!(job(&ws, &turn).await.saved);
    let retried = u64::try_from(later.as_second()).expect("a time after 1970");
    assert!(saved_at() >= Some(retried), "the no-op saved the turn");
    assert!(known(&ws, &fleet).await.is_empty(), "after the no-op reply");
    ws.cleanup().await;
}

/// Forgetting and telling the waiting turn are one change: when the turn cannot
/// be told, the person reads that nothing was forgotten, and nothing was.
#[tokio::test(flavor = "multi_thread")]
async fn test_integration_a_forget_that_cannot_reach_the_waiting_turn_forgets_nothing() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let ws = Workspace::create().await;
    let now = af_core::clock::now();
    let hour_ago = af_core::clock::before(now, Duration::from_hours(1));
    let backend = backend(&ws, &Account::funded()).await;
    let fleet = taught(&ws, "held-heron").await;
    let (turn, _worker) = queued(&ws, &fleet, &backend, hour_ago).await;
    let lane = afd_db::test_util::TestDatabase::shared();
    let owner = lane.open(afd_db::config::DbRole::Migrator, &[]).await;
    let connection = owner.acquire().await.expect("an owner connection");
    let mut holder = sqlx::Transaction::begin(connection, None)
        .await
        .expect("the holder's transaction opens");
    sqlx::query("SELECT 1 FROM memory.ingest_jobs WHERE turn_id = $1 FOR UPDATE")
        .bind(&turn)
        .execute(&mut *holder)
        .await
        .expect("the holder locks the waiting turn");

    let refused = ws.memories.forget(&ws.id, &fleet, KEY).await;

    let refused = refused.expect_err("the waiting turn cannot be told");
    assert_eq!(refused.detail(), afd_memory::error::detail::FORGET_FAILED);
    assert_eq!(known(&ws, &fleet).await, [LEARNED]);
    holder.rollback().await.expect("the holder lets go");
    owner.close().await;
    ws.cleanup().await;
}

// Value: protects=a fact a newer turn deleted stays deleted; fails_when=an
// older turn still waiting adds it again; seam=the newer turn's own delete and
// the older one's payload.
#[tokio::test(flavor = "multi_thread")]
async fn test_integration_a_fact_a_newer_turn_deleted_is_not_brought_back_by_an_older_one() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("older-owl", Grants::default()).await;
    let account = Account::funded();
    let backend = backend(&ws, &account).await;
    let now = af_core::clock::now();
    let scope = MemoryScope {
        workspace_id: ws.id.clone(),
        fleet_id: fleet.clone(),
        include_shared: false,
    };
    let two_hours_ago = af_core::clock::before(now, Duration::from_hours(2));
    let hour_ago = af_core::clock::before(now, Duration::from_hours(1));
    let (first, worker) = queued(&ws, &fleet, &backend, two_hours_ago).await;
    assert_eq!(worker.process_once(now).await.expect("a drain"), 1);
    assert!(job(&ws, &first).await.saved);
    assert_eq!(known(&ws, &fleet).await.len(), 1, "the fact was learned");
    let (older, _) = queued(&ws, &fleet, &backend, hour_ago).await;

    let delete = json!({"op": "DELETE", "id": 0});
    *account.asks.lock().expect("fixture mutex is unpoisoned") = Some(delete);
    let scrub = Scrub::of(std::iter::empty::<(String, &str)>()).expect("empty scrub");
    let gone = "Staging is gone.".to_owned();
    let newer = ScrubbedTurn::scrub(mint_id(), &scrub, gone, String::new(), false);
    backend
        .ingest_turn(&scope, &newer, Duration::from_secs(5))
        .await
        .expect("the newer turn is saved first");
    *account.asks.lock().expect("fixture mutex is unpoisoned") = None;

    assert_eq!(worker.process_once(now).await.expect("a drain"), 1);

    assert!(job(&ws, &older).await.saved);
    assert_eq!(known(&ws, &fleet).await, Vec::<String>::new());
    ws.cleanup().await;
}

// Value: protects=turns settled while the embedding model is set wrong are
// saved once it is right; fails_when=each is given up on, or the log does not
// say what to correct; seam=the vector's length, the queue and the worker.
#[tokio::test]
async fn test_integration_a_wrong_embedding_model_keeps_the_turn_and_says_what_it_needs() {
    let _guard = INGEST_QUEUE_LOCK.lock().await;
    let ws = Workspace::create().await;
    let fleet = ws.fleet("narrow-nightjar", Grants::default()).await;
    let account = Account::funded();
    let backend = backend(&ws, &account).await;
    *account.vector.lock().expect("fixture mutex is unpoisoned") = Some(768);
    let now = af_core::clock::now();
    let (turn, worker) = queued(&ws, &fleet, &backend, now).await;
    let metrics = af_observability::test_util::Capture::install();
    let failed_at = || metrics.gauge("agentsfleet_memory_last_failed_save_seconds", &[]);
    let logged = Capture::install();

    assert_eq!(worker.process_once(now).await.expect("a drain"), 1);

    assert!(job(&ws, &turn).await.waits_after(1), "it is tried again");
    assert!(failed_at() >= Some(u64::try_from(now.as_second()).expect("a date")));
    let events = logged.events();
    let refused = events
        .iter()
        .find(|event| event.field("error_code") == Some("unusable_vector"))
        .expect("the failure is logged");
    assert_eq!(refused.field("vector_length"), Some("768"));
    assert_eq!(refused.field("vector_needed"), Some("1536"));

    *account.vector.lock().expect("fixture mutex is unpoisoned") = None;
    let later = af_core::clock::after(now, Duration::from_mins(1));
    assert_eq!(worker.process_once(later).await.expect("a drain"), 1);
    assert!(job(&ws, &turn).await.saved);
    ws.cleanup().await;
}
