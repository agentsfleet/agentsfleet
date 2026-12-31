//! An assignment finds a prior narrative by its fleet and logical identity.

use super::{Fixtures, relation_scans, run};
use crate::report_seed::held_in;
use af_core::id::Uuid7;
use afd_db::config::DbRole;
use afd_fleet::run::sql::queue::ASSIGN_HEAD;
use sqlx::{Connection as _, PgConnection};

const RETAINED: &str = "WITH events AS (INSERT INTO loops.done_turns \
    (thread_id,fleet_id,workspace_id,id,actor,kind,status,request_json,opened_at,settled_at, \
    created_at) \
    SELECT l.thread_id,l.fleet_id,l.workspace_id,uuidv7(),'fixture','chat','processed','{}',now(),now(), \
    now() \
    FROM loops.runs l,generate_series(1,4000) n WHERE l.id=$1 RETURNING id AS turn_id) \
    INSERT INTO loops.runs (id,thread_id,runner_id,fleet_id,workspace_id,tenant_id,turn_id, \
    turn_created_at,posture,provider,model,last_metered_at,fencing_token,run_expires_at, \
    status,created_at,updated_at) \
    SELECT uuidv7(),l.thread_id,l.runner_id,l.fleet_id,l.workspace_id,l.tenant_id,e.turn_id,l.turn_created_at, \
    l.posture,l.provider,l.model,l.last_metered_at,0,l.run_expires_at,$2,l.created_at,now() \
    FROM loops.runs l CROSS JOIN events e WHERE l.id=$1";
const FRESH: &str = "WITH ended AS (DELETE FROM loops.active_turns \
    WHERE fleet_id=$1 RETURNING *) \
    , archived AS (INSERT INTO loops.done_turns \
      (id,sequence,thread_id,fleet_id,workspace_id,kind,actor,status,producer,producer_key, \
       payload_digest,request_json,reply_provider,reply_address,resumes_turn_id,run_fence, \
       input_run_id,input_fence,opened_at,interpreted_at,settled_at,durable_task_id, \
       durable_task_generation,durable_task_activity,durable_task_activity_sequence, \
       opening_counted,created_at) \
      SELECT id,sequence,thread_id,fleet_id,workspace_id,kind,actor,status,producer,producer_key, \
             payload_digest,request_json,reply_provider,reply_address,resumes_turn_id,run_fence, \
             input_run_id,input_fence,opened_at,interpreted_at,now(),durable_task_id, \
             durable_task_generation,durable_task_activity,durable_task_activity_sequence, \
             (opened_at IS NOT NULL),created_at FROM ended) \
    INSERT INTO loops.active_turns (id,thread_id,fleet_id,workspace_id,producer,producer_key,payload_digest, \
    actor,kind,status,request_json,created_at,updated_at) \
    SELECT uuidv7(),fleet_id,fleet_id,workspace_id,'steer','fresh-plan','fixture','fixture','chat', \
    'queued','{}',now(),now() FROM ended";

// Value: protects=indexed run-transition lookups; fails_when=identity lookup
// scans a backlog; why_new=small histories hide unbounded index keys; seam=none;
// no_claim=full assignment or discovery cost is constant in fleet population.
#[tokio::test]
async fn prior_run_lookup_probes_the_run_event_index_for_fresh_and_reassigned_heads() {
    let held = held_in(Fixtures::create_isolated().await).await;
    let owner = held.fixtures.open(DbRole::Migrator).await;
    let mut connection = owner.acquire().await.expect("plan owner");
    let mut tx = connection.begin().await.expect("plan fixture");
    super::meter::assert_point_lookups(&mut tx, &held).await;
    sqlx::query(RETAINED)
        .bind(&held.run_key)
        .bind(afd_state::sql::RUN_STATUS_REPORTED)
        .execute(&mut *tx)
        .await
        .expect("retained history");
    for table in ["loops.active_turns", "loops.done_turns", "loops.runs"] {
        run(&mut tx, &format!("ANALYZE {table}")).await;
    }
    sqlx::query("UPDATE loops.threads SET run_expires_at=now()-interval '1 second' WHERE id=$1")
        .bind(&held.fleet)
        .execute(&mut *tx)
        .await
        .expect("expired thread");
    run(&mut tx, super::FORCE_GENERIC).await;
    for fresh in [false, true] {
        run(&mut tx, "SAVEPOINT assignment_probe").await;
        if fresh {
            sqlx::query(FRESH)
                .bind(&held.fleet)
                .execute(&mut *tx)
                .await
                .expect("fresh head");
        }
        let plan = assignment_plan(&mut tx, &held.fleet, &held.runner).await;
        // Runs carry the event they ran, so the prior-run lookup is one
        // index probe on `loops.runs` by `turn_id`. The assignment reads
        // `thread.turns` for its head and opens it in the same update.
        let prior = relation_scans(&plan, "runs");
        assert!(
            prior.iter().any(|scan| scan["Index Cond"]
                .as_str()
                .is_some_and(|condition| condition.contains("turn_id"))),
            "fresh={fresh}: {plan}"
        );
        run(&mut tx, "ROLLBACK TO SAVEPOINT assignment_probe").await;
    }
    tx.rollback().await.expect("discard plan fixture");
    drop(connection);
    owner.close().await;
    held.fixtures.cleanup().await;
}

async fn assignment_plan(
    connection: &mut PgConnection,
    fleet: &Uuid7,
    runner: &Uuid7,
) -> serde_json::Value {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "EXPLAIN (ANALYZE, FORMAT JSON) {ASSIGN_HEAD}"
    )))
    .bind(fleet)
    .bind(runner)
    .bind(afd_runner::timing::RUN_TTL)
    .bind(afd_runner::timing::RUNNER_OFFLINE_AFTER)
    .bind(afd_state::sql::RUNNER_STATUS_ACTIVE)
    .bind(afd_state::sql::RUN_STATUS_ACTIVE)
    .bind(afd_state::sql::RUN_STATUS_EXPIRED)
    .bind(af_wire::durable_task::CAPABILITY)
    .bind(af_wire::durable_task::DurableTaskState::Ready.as_str())
    .bind(af_wire::durable_task::DurableTaskState::Running.as_str())
    .bind(afd_state::sql::FLEET_STATUS_ACTIVE)
    .bind(af_core::turn::status::RECEIVED)
    .bind(true)
    .bind(afd_turns::Producer::QuestionAnswer.as_str())
    .bind(None::<&Uuid7>)
    .bind(afd_billing::nanos::MS_PER_SEC)
    .bind(afd_billing::RUN_NANOS_PER_SEC)
    .bind(af_wire::usage::LineKind::Runtime.as_str())
    .bind(i64::from(u32::MAX))
    .bind(afd_db::test_util::mint_id())
    .bind(None::<&Uuid7>)
    .bind(af_core::lane::lane_type::CHAT)
    .bind(af_core::lane::lane_type::TASK)
    .bind(af_core::lane::status::RUNNING)
    .bind(afd_turns::Producer::SlackMention.as_str())
    .bind(afd_app::Provider::Slack.id())
    .bind(afd_app::slack::PERSON_ACTOR_PATTERN)
    .bind(afd_app::slack::PERSON_ACTOR_SEPARATOR)
    .bind(None::<i64>)
    .bind(af_core::lane::status::ASSIGNING)
    .fetch_one(connection)
    .await
    .expect("prepared production assignment plan")
}
