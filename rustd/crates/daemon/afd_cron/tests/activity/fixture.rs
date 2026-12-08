//! Explicit schedule inputs and public history reads shared by these scenarios.

use af_core::id::Uuid7;
use afd_cron::{Change, NewSchedule, Schedule, Source};
use afd_turns::view::{History, TurnDetailRow};
use serde_json::{Value, json};

use crate::support::{CronLane, SEED_AT};

pub(super) const MESSAGE: &str = "Review support failures — 東京 🦉";
pub(super) const DESCRIPTION: &str = "At 9:00 AM (Asia/Kolkata)";
pub(super) const EXPRESSION: &str = "0 9 * * *";
pub(super) const ZONE: &str = "Asia/Kolkata";

pub(super) const fn new(fleet: &Uuid7) -> NewSchedule<'_> {
    NewSchedule {
        fleet,
        source: Source::Api,
        cron: EXPRESSION,
        timezone: ZONE,
        message: MESSAGE,
        once: false,
        exact_timing: false,
        max_iterations: None,
        daemon: true,
    }
}

pub(super) async fn registered(lane: &CronLane) -> Schedule {
    lane.store
        .create(&lane.workspace_id(), new(&lane.fleet_id()), SEED_AT)
        .await
        .expect("create transaction")
        .expect("native input accepted")
}

pub(super) async fn change(lane: &CronLane, row: &Schedule, change: Change<'_>) -> Schedule {
    lane.store
        .change_in_workspace(
            &lane.workspace_id(),
            &lane.fleet_id(),
            &row.schedule_id,
            change,
            SEED_AT,
        )
        .await
        .expect("native mutation")
        .expect("schedule exists")
}

pub(super) async fn thread(lane: &CronLane) -> Vec<TurnDetailRow> {
    History::new(lane.database.clone())
        .thread_page(
            &lane.workspace_id(),
            &lane.fleet_id(),
            None,
            afd_turns::view::THREAD_MAX_LIMIT,
        )
        .await
        .expect("reload native fleet history")
}

pub(super) async fn receipts(lane: &CronLane) -> Vec<Value> {
    thread(lane)
        .await
        .into_iter()
        .filter_map(|event| {
            if event.row.event_type != afd_turns::view::activity::EVENT_TYPE_ACTIVITY {
                return None;
            }
            assert_eq!(
                (event.row.actor.as_str(), event.row.status.as_str()),
                ("system", "recorded")
            );
            assert_eq!((event.response_text, event.tool_calls), (None, None));
            Some(serde_json::from_str(&event.request_json).expect("typed receipt JSON"))
        })
        .collect()
}

pub(super) fn fact(id: &Uuid7, kind: &str, status: &str, message: &str) -> Value {
    json!({"kind":kind,"schedule_id":id.as_str(),"description":DESCRIPTION,
        "message":message,"status":status,"sync":"synced"})
}

pub(super) fn changed(id: &Uuid7, change: &str, status: &str, message: &str) -> Value {
    json!({"kind":"schedule_changed","change":change,"schedule_id":id.as_str(),
        "description":DESCRIPTION,"message":message,"status":status,"sync":"synced"})
}

pub(super) fn same_facts(mut actual: Vec<Value>, mut expected: Vec<Value>) {
    actual.sort_by_key(Value::to_string);
    expected.sort_by_key(Value::to_string);
    assert_eq!(actual, expected);
}

pub(super) async fn no_work(lane: &CronLane) {
    let mut connection = lane.connection().await;
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT \
        (SELECT count(*) FROM thread.turns WHERE thread_id=$1 AND settled_at IS NULL), \
        (SELECT count(*) FROM fleet.durable_tasks WHERE fleet_id=$1)",
    )
    .bind(&lane.fleet)
    .fetch_one(&mut *connection)
    .await
    .expect("work ownership");
    assert_eq!(counts, (0, 0));
}
