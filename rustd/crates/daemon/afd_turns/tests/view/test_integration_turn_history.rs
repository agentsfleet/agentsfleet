//! An admitted event is named by its `thread.turns` row id,
//! and the history keyset `(created_at, turn_id)` reads two such events in one
//! millisecond newest-first, each once, across a page boundary. An id no
//! turn minted names nothing.
//!
//! Lives here rather than beside the receipts in `afd_turns`, because the
//! history read is this crate's and `afd_turns` cannot depend on it.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;
use af_wire::turn::TurnKind;
use afd_db::test_util::mint_id;
use afd_turns::view::{Cursor, Filter, History, THREAD_MAX_LIMIT, TurnDetailRow, next_cursor};
use afd_turns::{IncomingTurn, Key, Producer};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;

use crate::support::TurnsLane;

/// The one millisecond both events are recorded at.
const SHARED_INSTANT: Timestamp = Timestamp::constant(1_800_000_000, 7_000_000);

fn turn<'a>(lane: &'a TurnsLane, key: &'a str) -> IncomingTurn<'a> {
    IncomingTurn {
        producer: Producer::Steer,
        key: Key::Repeated(key),
        fleet: &lane.fleet,
        workspace: &lane.workspace,
        actor: "steer:api",
        event_type: TurnKind::Chat,
        request_json: r#"{"message":"history fixture"}"#,
        reply: afd_turns::Reply::None,
        sender_id: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn two_turns_in_one_millisecond_list_once_newest_first() {
    let lane = TurnsLane::open().await;
    let ledger = lane.turns();
    let mut ids = Vec::new();
    for name in ["first", "second"] {
        let key = format!("{}-{name}", lane.fleet);
        let admitted = ledger
            .admit(turn(&lane, &key))
            .await
            .expect("the turn is taken");
        // Delivered as the worker records it: under the turn's own id,
        // both at one instant so only the id can break the tie.
        lane.seed_event(&admitted.stored.id, SHARED_INSTANT).await;
        ids.push(admitted.stored.id);
    }
    let mut newest_first = ids.clone();
    newest_first.sort_by(|older, newer| newer.cmp(older));

    let history = History::new(lane.database.clone());
    let (workspace, fleet) = (&lane.workspace, &lane.fleet);
    let filter = Filter::default();

    let whole = history
        .page_for_workspace(workspace, Some(fleet), &filter, None, 10)
        .await
        .expect("a page reads");
    let listed: Vec<_> = whole.iter().map(|row| row.turn_id.clone()).collect();
    assert_eq!(listed, newest_first);

    // One row a page: the cursor pair carries the tie across the boundary.
    let mut walked = Vec::new();
    let mut cursor = None;
    loop {
        let page = history
            .page_for_workspace(workspace, Some(fleet), &filter, cursor.as_ref(), 1)
            .await
            .expect("a page reads");
        walked.extend(page.iter().map(|row| row.turn_id.clone()));
        match next_cursor(&page, 1) {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(walked, newest_first, "each listed once, in keyset order");

    let first = ids.first().expect("two turns were made");
    let found = history
        .detail(workspace, fleet, first)
        .await
        .expect("the detail reads")
        .expect("the row id names the event");
    assert_eq!(&found.row.turn_id, first);
    let unadmitted = history
        .detail(workspace, fleet, &mint_id())
        .await
        .expect("the detail reads");
    assert!(unadmitted.is_none(), "an id no turn minted names nothing");

    lane.cleanup().await;
}

/// A thread page serves the largest size the route accepts: the store reads
/// that many rows and the one past them that says a next page exists.
#[tokio::test(flavor = "multi_thread")]
async fn a_thread_page_of_100_is_served() {
    let lane = TurnsLane::open().await;
    let ledger = lane.turns();
    let stored = THREAD_MAX_LIMIT + 2;
    for number in 0..stored {
        let key = format!("{}-page-{number}", lane.fleet);
        let admitted = ledger
            .admit(turn(&lane, &key))
            .await
            .expect("the turn is taken");
        lane.seed_event(&admitted.stored.id, SHARED_INSTANT).await;
    }

    let history = History::new(lane.database.clone());
    let page = history
        .thread_page(&lane.workspace, &lane.fleet, None, THREAD_MAX_LIMIT + 1)
        .await
        .expect("a page reads");

    let read = i64::try_from(page.len()).expect("a page length fits an i64");
    assert_eq!(
        read,
        THREAD_MAX_LIMIT + 1,
        "a full page and the row past it"
    );

    lane.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn filtered_thread_page_pages_by_event_type_with_and_without_cursor() {
    let lane = TurnsLane::open().await;
    let ledger = lane.turns();
    for number in 0..3 {
        let key = format!("{}-filtered-{number}", lane.fleet);
        let admitted = ledger
            .admit(turn(&lane, &key))
            .await
            .expect("the turn is taken");
        lane.seed_event(&admitted.stored.id, SHARED_INSTANT).await;
    }

    let history = History::new(lane.database.clone());
    let first_page = history
        .filtered_thread_page(&lane.workspace, &lane.fleet, None, 2, Some("chat"))
        .await
        .expect("first filtered page");
    assert_eq!(first_page.len(), 2);
    let last = first_page.last().expect("second row present");
    let cursor = Cursor {
        created_at: last.row.created_at,
        turn_id: last.row.turn_id.clone(),
    };
    let next_page = history
        .filtered_thread_page(&lane.workspace, &lane.fleet, Some(&cursor), 2, Some("chat"))
        .await
        .expect("next filtered page");
    assert_eq!(next_page.len(), 1);

    lane.cleanup().await;
}

const INSERT_USAGE: &str = "INSERT INTO billing.usage_events
    (id, run_id, kind, seq, tenant_id, workspace_id, fleet_id, turn_id,
     provider, model, posture, requested_at, input_token_count,
     cached_input_token_count, cache_write_token_count, cache_write_5m_token_count,
     cache_write_1h_token_count, output_token_count, runtime_ms,
     unpriced_token_count, charged_nanos, created_at)
  VALUES ($1, $2, 'model', $3, $4, $5, $6, $7,
          'anthropic', 'claude', 'platform', $8, 10, 0, 0, 0, 0, 5, 0, 0, $9, $8)";

const INSERT_TASK_THREAD: &str = "INSERT INTO loops.threads
    (id, workspace_id, fleet_id, tenant_id, thread_type, status,
     fencing_token, run_expires_at, created_at, updated_at)
  VALUES ($1, $2, $3, $4, 'task', 'idle', 0, $5, $5, $5)";

const INSERT_TASK_ITEM: &str = "INSERT INTO fleet.task_items
    (id, fleet_id, workspace_id, turn_id, binding_key, ordinal,
     binding_digest, action, durable_task_id, created_at, updated_at)
  VALUES ($1, $2, $3, $4, $5, 0, 'digest', 'create', $6, $7, $7)";

const INSERT_TASK: &str = "INSERT INTO fleet.tasks
    (id, fleet_id, workspace_id, tenant_id, originating_task_item_id,
     title, objective, questions, goal_hash, target, status, resource_version, generation,
     stop_generation, input_sequence, covered_input_sequence, commit_sequence,
     confirmed_commit_sequence, used_model_nanos, used_running_nanos, used_runs,
     used_commits, used_decision_calls, created_at, updated_at)
  VALUES ($1, $2, $3, $4, $5, $6, 'obj', '[]'::jsonb, 'hash', '{}'::jsonb, 'active',
     1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, $7, $7)";

const INSERT_TASK_TURN: &str = "INSERT INTO loops.done_turns
    (thread_id, fleet_id, workspace_id, id, actor, kind, status,
     request_json, durable_task_id, opened_at, settled_at, created_at)
  VALUES ($1, $1, $2, $3, 'steer:api', 'chat', 'processed', '{}'::jsonb, $4, $5, $5, $5)";

const INSERT_ACTIVE_TRIO: &str = "INSERT INTO loops.active_turns
    (id, thread_id, fleet_id, workspace_id, actor, kind, status, producer,
     producer_key, payload_digest, request_json, opened_at, created_at, updated_at)
  VALUES
    ($1, $4, $4, $5, 'steer:api', 'chat', 'running', 'steer', 'k1', 'd', '{}'::jsonb, $6, $6, $6),
    ($2, $4, $4, $5, 'steer:api', 'chat', 'queued', 'steer', 'k2', 'd', '{}'::jsonb, NULL, $6, $6),
    ($3, $4, $4, $5, 'webhook:gh', 'webhook', 'queued', 'webhook', 'k3', 'd', '{}'::jsonb, NULL, $6, $6)";

async fn seed_usage(lane: &TurnsLane, turn_id: &Uuid7, seq: i64, charged_nanos: i64) {
    sqlx::query(INSERT_USAGE)
        .bind(mint_id())
        .bind(mint_id())
        .bind(seq)
        .bind(&lane.tenant)
        .bind(&lane.workspace)
        .bind(&lane.fleet)
        .bind(turn_id)
        .bind(SHARED_INSTANT.to_sqlx())
        .bind(charged_nanos)
        .execute(&mut *lane.connection().await)
        .await
        .expect("seed usage event");
}

async fn seed_task_turn(lane: &TurnsLane, turn_id: &Uuid7, title: &str, at: Timestamp) -> Uuid7 {
    let (task_id, item_id, ts) = (mint_id(), mint_id(), at.to_sqlx());
    let mut conn = lane.connection().await;
    let mut tx = sqlx::Connection::begin(&mut *conn).await.expect("tx");
    sqlx::query(INSERT_TASK_THREAD)
        .bind(&task_id)
        .bind(&lane.workspace)
        .bind(&lane.fleet)
        .bind(&lane.tenant)
        .bind(ts)
        .execute(&mut *tx)
        .await
        .expect("task thread");
    sqlx::query(INSERT_TASK_ITEM)
        .bind(&item_id)
        .bind(&lane.fleet)
        .bind(&lane.workspace)
        .bind(turn_id)
        .bind(mint_id())
        .bind(&task_id)
        .bind(ts)
        .execute(&mut *tx)
        .await
        .expect("task item");
    sqlx::query(INSERT_TASK)
        .bind(&task_id)
        .bind(&lane.fleet)
        .bind(&lane.workspace)
        .bind(&lane.tenant)
        .bind(&item_id)
        .bind(title)
        .bind(ts)
        .execute(&mut *tx)
        .await
        .expect("durable task");
    sqlx::query(INSERT_TASK_TURN)
        .bind(&lane.fleet)
        .bind(&lane.workspace)
        .bind(turn_id)
        .bind(&task_id)
        .bind(ts)
        .execute(&mut *tx)
        .await
        .expect("task turn");
    tx.commit().await.expect("commit");
    task_id
}

async fn walk_thread_by_two(history: &History, lane: &TurnsLane) -> Vec<TurnDetailRow> {
    let mut rows = Vec::new();
    let mut cursor: Option<Cursor> = None;
    loop {
        let page = history
            .thread_page(&lane.workspace, &lane.fleet, cursor.as_ref(), 2)
            .await
            .expect("thread page reads");
        let full = page.len() == 2;
        cursor = page
            .last()
            .filter(|_| full)
            .map(|last| Cursor::after(last.row.created_at, &last.row.turn_id));
        rows.extend(page);
        if cursor.is_none() {
            return rows;
        }
    }
}

/// Proves batched `cost_nanos` (`NULL` vs `0` vs summed legs), `durable_task_title`,
/// active opened vs unopened queued visibility, and cursor tie-breaking parity.
#[tokio::test(flavor = "multi_thread")]
async fn thread_page_preserves_null_zero_summed_costs_tasks_and_active_turns() {
    let lane = TurnsLane::open().await;
    let (t_no_cost, t_zero, t_summed, t_task) = (mint_id(), mint_id(), mint_id(), mint_id());
    let (t_open, t_queued, t_hidden) = (mint_id(), mint_id(), mint_id());
    let t_later = Timestamp::constant(1_800_000_001, 0);

    lane.seed_event(&t_no_cost, SHARED_INSTANT).await;
    lane.seed_event(&t_zero, SHARED_INSTANT).await;
    lane.seed_event(&t_summed, SHARED_INSTANT).await;
    let task_id = seed_task_turn(&lane, &t_task, "Ship checkout", SHARED_INSTANT).await;
    seed_usage(&lane, &t_zero, 0, 0).await;
    seed_usage(&lane, &t_summed, 0, 50_000).await;
    seed_usage(&lane, &t_summed, 1, 5_555).await;
    sqlx::query(INSERT_ACTIVE_TRIO)
        .bind(&t_open)
        .bind(&t_queued)
        .bind(&t_hidden)
        .bind(&lane.fleet)
        .bind(&lane.workspace)
        .bind(t_later.to_sqlx())
        .execute(&mut *lane.connection().await)
        .await
        .expect("seed active turns");

    let walked = walk_thread_by_two(&History::new(lane.database.clone()), &lane).await;
    assert_eq!(walked.len(), 6, "hidden unopened webhook turn is excluded");
    let by_id = |id: &Uuid7| {
        walked
            .iter()
            .find(|r| &r.row.turn_id == id)
            .expect("present")
    };
    assert_eq!(by_id(&t_no_cost).row.cost_nanos, None);
    assert_eq!(by_id(&t_zero).row.cost_nanos, Some(0));
    assert_eq!(by_id(&t_summed).row.cost_nanos, Some(55_555));
    assert_eq!(by_id(&t_task).row.durable_task_id.as_ref(), Some(&task_id));
    assert_eq!(
        by_id(&t_task).row.durable_task_title.as_deref(),
        Some("Ship checkout")
    );
    assert_eq!(by_id(&t_no_cost).row.durable_task_title, None);
    assert_eq!(by_id(&t_open).row.cost_nanos, None);
    assert_eq!(by_id(&t_queued).row.cost_nanos, None);
    assert!(walked.iter().all(|r| r.row.turn_id != t_hidden));
    lane.cleanup().await;
}
