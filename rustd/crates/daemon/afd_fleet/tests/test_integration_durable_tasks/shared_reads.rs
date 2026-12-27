//! Read-only task verbs share thread/run locks with sibling readers, still wait
//! for authority writers, and enforce stale-fence and run-expiry refusals.

use std::time::Duration;

use af_core::{error_code, etag::sha256_hex, id::Uuid7};
use af_wire::durable_task::{
    DurableTaskEffectState, DurableTaskEffectsQuery, DurableTaskInputsQuery,
};
use afd_db::test_util::mint_id;
use afd_fleet::durable_task::{DurableTaskLifecycle as _, PreparedDurableTask, PreparedPlan};
use serde_json::json;
use sqlx::{Connection as _, Postgres, Transaction, pool::PoolConnection};
use tokio::time::{interval, timeout};

use super::fixture::{Case, GOALS, exercise, questions};

const LOCK_NOT_AVAILABLE: &str = "55P03";
const THREAD_NOWAIT: &str = "SELECT id FROM loops.threads WHERE id = $1 FOR NO KEY UPDATE NOWAIT";
const RUN_NOWAIT: &str = "SELECT id FROM loops.runs WHERE id = $1 FOR NO KEY UPDATE NOWAIT";
const SEED_EFFECT_SQL: &str = "\
INSERT INTO fleet.task_commits (\
    id, durable_task_id, fleet_id, workspace_id, source_item_id,\
    original_run_id, original_runner_id, original_fence,\
    durable_task_generation, stop_generation, ordinal, operation_id,\
    covered_input_sequence, expected_head, tested_tree, request_digest,\
    github_repository_id, github_installation_id, issuance_expires_at,\
    status, target, created_at, updated_at\
) SELECT $1, id, fleet_id, workspace_id, originating_task_item_id,\
    $3, $4, $5, generation, stop_generation, 1, $6, 0, $7, $8, $9,\
    101, 202, now() + interval '1 minute', 'refused', target, now(), now()\
  FROM fleet.tasks WHERE id = $2";

async fn db(case: &Case) -> PoolConnection<Postgres> {
    case.held.fixtures.database.acquire().await.expect("db")
}

fn inputs_query(case: &Case) -> garde::Valid<DurableTaskInputsQuery> {
    garde::Unvalidated::new(DurableTaskInputsQuery {
        fencing_token: case.run().fencing_token,
        starting_after: None,
        after_input_sequence: None,
        limit: 10,
    })
    .validate()
    .expect("bounded input query")
}

fn effects_query(case: &Case, task: &Uuid7) -> garde::Valid<DurableTaskEffectsQuery> {
    garde::Unvalidated::new(DurableTaskEffectsQuery {
        fencing_token: case.run().fencing_token,
        durable_task_id: task.to_string(),
        ordinal_after: 0,
        starting_after: None,
        limit: 10,
    })
    .validate()
    .expect("bounded effect query")
}

async fn run_thread_id(case: &Case) -> Uuid7 {
    sqlx::query_scalar("SELECT thread_id FROM loops.runs WHERE id = $1")
        .bind(&case.held.run_key)
        .fetch_one(&mut *db(case).await)
        .await
        .expect("run thread_id")
}

async fn attach_with_effect(case: &Case) -> (Uuid7, Uuid7) {
    let target = json!({
        "kind": "existing_pr", "repository": "acme/widgets",
        "repository_id": 101, "installation_id": 202, "number": 42,
        "branch": "fix/shared-reads", "base": "main",
        "head": "0".repeat(40), "tree": "1".repeat(40),
        "url": "https://github.com/acme/widgets/pull/42"
    });
    let goal = GOALS.first().copied().expect("goal");
    let item = PreparedDurableTask::from_parts(
        goal.to_owned(),
        goal.to_owned(),
        questions(),
        sha256_hex(goal.as_bytes()),
        target.to_string(),
    );
    let plan =
        PreparedPlan::from_parts(case.held.turn_id.clone(), "shared-read".into(), vec![item]);
    let accepted = case.tasks.bind(case.run(), &plan).await.expect("bind");
    let task = accepted
        .items
        .first()
        .and_then(|i| i.durable_task_id.as_ref())
        .expect("task")
        .clone();
    case.attach(&task).await;
    let effect = mint_id();
    let run = case.run();
    sqlx::query(SEED_EFFECT_SQL)
        .bind(&effect)
        .bind(&task)
        .bind(run.run_id)
        .bind(run.runner_id)
        .bind(i64::try_from(run.fencing_token).expect("fence"))
        .bind(mint_id())
        .bind("0".repeat(40))
        .bind("1".repeat(40))
        .bind("a".repeat(64))
        .execute(&mut *db(case).await)
        .await
        .expect("seeded refused effect");
    (task, effect)
}

async fn hold_shared_locks(
    tx: &mut Transaction<'_, Postgres>,
    thread_id: &Uuid7,
    run_id: &Uuid7,
    turn_id: Option<&Uuid7>,
) {
    const Q_T: &str = "SELECT id FROM loops.threads WHERE id = $1 FOR SHARE";
    const Q_R: &str = "SELECT id FROM loops.runs WHERE id = $1 FOR SHARE";
    const Q_A: &str = "SELECT id FROM loops.active_turns WHERE id = $1 FOR SHARE";
    for (sql, id) in [(Q_T, Some(thread_id)), (Q_R, Some(run_id)), (Q_A, turn_id)] {
        if let Some(id) = id {
            sqlx::query(sql)
                .bind(id)
                .fetch_one(&mut **tx)
                .await
                .expect("FOR SHARE lock");
        }
    }
}

async fn assert_mutator_blocked_then_unblocked(
    case: &Case,
    reader: Transaction<'_, Postgres>,
    thread_id: &Uuid7,
) {
    let mut conn = db(case).await;
    let targets = [(THREAD_NOWAIT, thread_id), (RUN_NOWAIT, &case.held.run_key)];
    for (sql, id) in targets {
        let mut tx = conn.begin().await.expect("mutator probe");
        let err = sqlx::query(sql)
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .expect_err("blocked");
        let code = err
            .as_database_error()
            .and_then(sqlx::error::DatabaseError::code);
        assert_eq!(code.as_deref(), Some(LOCK_NOT_AVAILABLE));
        tx.rollback().await.expect("rollback probe");
    }
    reader.commit().await.expect("commit shared reader");
    let mut tx = conn.begin().await.expect("post-release mutator");
    for (sql, id) in targets {
        sqlx::query(sql)
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .expect("lock free after commit");
    }
    tx.commit().await.expect("commit post-release");
}

async fn wait_for_blocked_reader(case: &Case, blocker_pid: i32) {
    let observed = async {
        let mut ticks = interval(Duration::from_millis(10));
        loop {
            ticks.tick().await;
            let blocked: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT FROM pg_stat_activity WHERE $1 = ANY(pg_blocking_pids(pid)))",
            )
            .bind(blocker_pid)
            .fetch_one(&mut *db(case).await)
            .await
            .expect("query pg_stat_activity");
            if blocked {
                break;
            }
        }
    };
    timeout(Duration::from_secs(2), observed)
        .await
        .expect("read verb must wait behind an exclusive writer");
}

async fn assert_waits_for_writer<T, F>(case: &Case, thread_id: &Uuid7, label: &str, read_verb: F)
where
    T: std::fmt::Debug,
    F: Future<Output = afd_fleet::Result<T>>,
{
    let mut conn = db(case).await;
    let mut writer = conn.begin().await.expect("writer tx");
    let pid: i32 = sqlx::query_scalar(
        "SELECT pg_backend_pid() FROM loops.threads WHERE id = $1 FOR NO KEY UPDATE",
    )
    .bind(thread_id)
    .fetch_one(&mut *writer)
    .await
    .expect("exclusive thread lock");
    let bump = async {
        wait_for_blocked_reader(case, pid).await;
        sqlx::query("UPDATE loops.threads SET fencing_token = fencing_token + 1 WHERE id = $1")
            .bind(thread_id)
            .execute(&mut *writer)
            .await
            .expect("advance authority fence");
        writer.commit().await.expect("commit writer");
    };
    let (res, ()) = tokio::join!(read_verb, bump);
    assert_eq!(
        res.expect_err(label).code(),
        error_code::RUN_STALE_FENCING_TOKEN,
        "{label}"
    );
    sqlx::query("UPDATE loops.threads SET fencing_token = $2 WHERE id = $1")
        .bind(thread_id)
        .bind(case.held.fence.as_i64())
        .execute(&mut *conn)
        .await
        .expect("restore fixture fence");
}

#[tokio::test]
async fn inputs_and_effect_reads_coexist_with_shared_run_and_thread_locks() {
    exercise(async |case| {
        verify_non_task_inputs_shared(case).await;
        verify_task_reads_shared(case).await;
    })
    .await;
}

async fn verify_non_task_inputs_shared(case: &Case) {
    let thread_id = run_thread_id(case).await;
    let mut conn = db(case).await;
    let mut reader = conn.begin().await.expect("shared reader tx");
    hold_shared_locks(
        &mut reader,
        &thread_id,
        &case.held.run_key,
        Some(&case.held.turn_id),
    )
    .await;

    let query = inputs_query(case);
    let page = timeout(
        Duration::from_secs(2),
        case.tasks.inputs(case.run(), &query),
    )
    .await
    .expect("non-task inputs read must not block on FOR SHARE locks")
    .expect("non-task inputs page");
    assert_eq!(page.source_turn_id, case.held.turn_id);
    assert_eq!(
        page.current_message.as_deref(),
        Some(GOALS.join("; ").as_str())
    );
    assert_mutator_blocked_then_unblocked(case, reader, &thread_id).await;
}

async fn verify_task_reads_shared(case: &Case) {
    let (task, effect_id) = attach_with_effect(case).await;
    let thread_id = run_thread_id(case).await;
    let mut conn = db(case).await;
    let mut reader = conn.begin().await.expect("shared task reader tx");
    hold_shared_locks(&mut reader, &thread_id, &case.held.run_key, None).await;

    let (iq, eq) = (inputs_query(case), effects_query(case, &task));
    let (inputs_res, one_res, list_res) = timeout(Duration::from_secs(2), async {
        tokio::join!(
            case.tasks.inputs(case.run(), &iq),
            case.tasks.effect(case.run(), &effect_id),
            case.tasks.effects(case.run(), &eq),
        )
    })
    .await
    .expect("inputs, effect, and effects must coexist with FOR SHARE locks");

    let task_id = inputs_res
        .expect("task inputs page")
        .current_durable_task
        .map(|ctx| ctx.durable_task_id);
    assert_eq!(task_id.as_deref(), Some(task.as_str()));
    let one = one_res.expect("single effect read");
    assert_eq!(
        (one.effect_id.as_str(), one.state),
        (effect_id.as_str(), DurableTaskEffectState::Refused)
    );
    let listed = list_res.expect("effects page");
    assert_eq!(listed.effects.len(), 1);
    assert_eq!(
        listed.effects.first().expect("one effect").effect_id,
        effect_id
    );
    assert_mutator_blocked_then_unblocked(case, reader, &thread_id).await;
}

#[tokio::test]
async fn inputs_and_effect_reads_wait_for_writers_and_refuse_stale_fence() {
    exercise(async |case| {
        let (task, effect_id) = attach_with_effect(case).await;
        let thread_id = run_thread_id(case).await;
        let (iq, eq) = (inputs_query(case), effects_query(case, &task));
        let (run, tasks) = (case.run(), &case.tasks);
        assert_waits_for_writer(case, &thread_id, "inputs", tasks.inputs(run, &iq)).await;
        assert_waits_for_writer(case, &thread_id, "effect", tasks.effect(run, &effect_id)).await;
        assert_waits_for_writer(case, &thread_id, "effects", tasks.effects(run, &eq)).await;
    })
    .await;
}

#[tokio::test]
async fn inputs_and_effect_reads_refuse_expired_runs() {
    exercise(async |case| {
        let (task, effect_id) = attach_with_effect(case).await;
        sqlx::query("UPDATE loops.runs SET run_expires_at = now() - interval '1m' WHERE id = $1")
            .bind(&case.held.run_key)
            .execute(&mut *db(case).await)
            .await
            .expect("expire run");

        let (iq, eq) = (inputs_query(case), effects_query(case, &task));
        let (run, tasks) = (case.run(), &case.tasks);
        let codes = [
            tasks
                .inputs(run, &iq)
                .await
                .expect_err("expired inputs")
                .code(),
            tasks
                .effect(run, &effect_id)
                .await
                .expect_err("expired effect")
                .code(),
            tasks
                .effects(run, &eq)
                .await
                .expect_err("expired effects")
                .code(),
        ];
        assert_eq!(codes, [error_code::RUN_NOT_FOUND; 3]);
    })
    .await;
}
