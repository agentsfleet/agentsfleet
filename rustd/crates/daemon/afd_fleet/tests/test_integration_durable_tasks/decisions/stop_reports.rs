//! `M265_001` §5 Dimension 5.1: every task stop (`done`, `blocked`, `paused`,
//! `cancelled`, question) writes one `durable_task_report` turn; metering
//! heavy usage writes none.

use std::{borrow::Cow, sync::Arc};

use af_core::{id::Uuid7, test_util::trace::Capture};
use af_wire::{
    durable_task::{
        DecisionDurableTaskVersion, DurableTaskDisposition, DurableTaskReport, DurableTaskState,
    },
    report::{Outcome, ReportRequest},
    usage::RequestUsage,
};
use afd_fleet::durable_task::{DurableTaskControl, DurableTaskLifecycle as _};
use afd_turns::{IncomingTurn, Key, Producer, Reply, Turns};

use super::super::{
    fixture::{Case, exercise, id},
    report_settlement::request,
};
use super::{
    fixture::Decisions,
    goal_evidence::{accepted, decided, goal, report},
};

const WRITTEN: &str = "dt_report_turn_written";

pub(super) type ReportRow = (Uuid7, String, Option<String>, Option<String>);

pub(in crate::test_integration_durable_tasks) async fn report_turns_for(
    case: &Case,
    task: &Uuid7,
) -> Vec<ReportRow> {
    let prefix = format!("{}:%", task.as_str());
    sqlx::query_as(
        "SELECT id, producer_key, reply_provider, reply_address FROM ( \
             SELECT id, producer_key, reply_provider, reply_address, sequence FROM loops.active_turns \
             WHERE fleet_id = $1 AND producer = $2 AND producer_key LIKE $3 AND durable_task_id IS NULL \
             UNION ALL \
             SELECT id, producer_key, reply_provider, reply_address, sequence FROM loops.done_turns \
             WHERE fleet_id = $1 AND producer = $2 AND producer_key LIKE $3 AND durable_task_id IS NULL \
         ) t ORDER BY sequence",
    )
    .bind(&case.held.fleet)
    .bind(Producer::DurableTaskReport.as_str())
    .bind(&prefix)
    .fetch_all(&mut *case.held.fixtures.database.acquire().await.expect("db"))
    .await
    .expect("query report turns")
}

pub(in crate::test_integration_durable_tasks) async fn start_one_task(
    case: &Case,
    tag: &str,
) -> Uuid7 {
    case.tasks
        .bind(case.run(), &case.plan(tag, 1))
        .await
        .expect("bind task")
        .items
        .first()
        .expect("one item")
        .durable_task_id
        .clone()
        .expect("task id")
}

pub(in crate::test_integration_durable_tasks) async fn run_report(
    case: &Case,
    tasks: &afd_fleet::durable_task::DurableTasks,
    req: &ReportRequest<'_>,
) {
    let mut plane = case.held.fixtures.plane();
    plane.durable_task_reports = Some(Arc::new(tasks.clone()));
    let at = af_core::clock::after(case.held.now, crate::report_seed::SLICE);
    plane
        .report_with(
            &case.held.runner,
            req,
            at,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("report commits");
}

#[expect(
    clippy::future_not_send,
    reason = "a thread-local trace `Capture` lives across `.await`; one thread polls it"
)]
async fn verify_done_and_replay(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = accepted(&fixture).await;
    let task_id = id(&task.durable_task_id);
    let call = decided(&fixture, goal(), &task, |_| {}).await;
    let req = request(
        case,
        Some(report(&task, DurableTaskDisposition::Complete, call)),
    );
    let captured = Capture::install();
    run_report(case, &fixture.tasks, &req).await;
    let event = captured.only(WRITTEN);
    drop(captured);
    assert_eq!(event.field("durable_task_id"), Some(task_id.as_str()));
    assert_eq!(event.field("generation"), Some("2"));
    assert_eq!(event.field("state"), Some("done"));
    run_report(case, &fixture.tasks, &req).await;
    let rows = report_turns_for(case, &task_id).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows.first().expect("one report").1,
        format!("{}:2", task_id.as_str())
    );
    fixture.model.finish().await.expect("model cleanup");
}

async fn verify_preexisting_report_is_reused(case: &Case) {
    let fixture = Decisions::create(case).await;
    let task = accepted(&fixture).await;
    let task_id = id(&task.durable_task_id);
    let call = decided(&fixture, goal(), &task, |_| {}).await;
    let key = format!("{}:2", task_id.as_str());
    let actor = format!("durable_task_report:{}", task_id.as_str());
    let turns = Turns::new(
        case.held.fixtures.database.clone(),
        case.held.fixtures.bus().clone(),
        af_crypto::entropy::Entropy::new(),
    );
    let incoming = IncomingTurn {
        producer: Producer::DurableTaskReport,
        key: Key::Repeated(&key),
        fleet: &case.scope.fleet_id,
        workspace: &case.scope.workspace_id,
        actor: &actor,
        event_type: af_wire::turn::TurnKind::Chat,
        request_json: r#"{"message":"Task completed","kind":"durable_task_report"}"#,
        reply: Reply::None,
        sender_id: None,
    };
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    let staged = turns
        .stage_without_fleet_lock(&mut db, incoming, Some("Task completed"))
        .await
        .expect("stage completed notice")
        .expect("new notice");
    drop(db);

    let req = request(
        case,
        Some(report(&task, DurableTaskDisposition::Complete, call)),
    );
    run_report(case, &fixture.tasks, &req).await;
    assert_eq!(
        report_turns_for(case, &task_id).await,
        [(staged, key, None, None)]
    );
    fixture.model.finish().await.expect("model cleanup");
}

#[expect(
    clippy::future_not_send,
    reason = "a thread-local trace `Capture` lives across `.await`; one thread polls it"
)]
async fn verify_control_cancel(case: &Case) {
    let task_id = start_one_task(case, "stop-cancel").await;
    let snap = case.tasks.read(&case.scope, &task_id).await.expect("snap");
    let captured = Capture::install();
    let cancelled = case
        .tasks
        .control(
            &case.scope,
            &task_id,
            &snap.etag(),
            snap.context.generation,
            DurableTaskControl::Cancel,
        )
        .await
        .expect("cancel task");
    let event = captured.only(WRITTEN);
    drop(captured);
    assert_eq!(cancelled.context.state, DurableTaskState::Cancelled);
    assert_eq!(event.field("state"), Some("cancelled"));
    assert_eq!(report_turns_for(case, &task_id).await.len(), 1);
}

/// Metering a run on a task with a thousand running hours writes no stop
/// report: usage totals stop nothing, so the task keeps running.
async fn verify_heavy_metering_stops_nothing(case: &Case) {
    let task_id = start_one_task(case, "heavy-metering").await;
    case.attach(&task_id).await;
    case.held
        .fixtures
        .seed_model_rate(crate::seed::PROVIDER, crate::seed::MODEL)
        .await;
    sqlx::query("UPDATE fleet.tasks SET used_running_nanos = 3600000000000000 WHERE id = $1")
        .bind(&task_id)
        .execute(&mut *case.held.fixtures.database.acquire().await.expect("db"))
        .await
        .expect("a thousand running hours");
    let at = af_core::clock::after(case.held.now, std::time::Duration::from_secs(5));
    let lines = [RequestUsage {
        seq: 1,
        at,
        input_tokens: 1_000,
        cached_input_tokens: 0,
        cache_write_tokens: 0,
        cache_write_5m_tokens: 0,
        cache_write_1h_tokens: 0,
        output_tokens: 500,
    }];
    // The wallet decides whether the run renews; the task's totals do not.
    let _renewal = case
        .held
        .fixtures
        .plane()
        .record_usage_report(
            &case.held.runner,
            &case.held.run_key,
            case.held.fence.as_u64(),
            &lines,
            at,
        )
        .await;
    assert_eq!(report_turns_for(case, &task_id).await.len(), 0);
    assert_eq!(
        case.tasks
            .read(&case.scope, &task_id)
            .await
            .expect("task")
            .context
            .state,
        DurableTaskState::Running
    );
}

#[expect(
    clippy::future_not_send,
    reason = "a thread-local trace `Capture` lives across `.await`; one thread polls it"
)]
async fn verify_question_and_continue(case: &Case, question: bool) {
    let tag = if question {
        "stop-question"
    } else {
        "stop-continue"
    };
    let task_id = start_one_task(case, tag).await;
    case.attach(&task_id).await;
    if question {
        let mut waiting = request(case, None);
        waiting.outcome = Outcome::Waiting;
        waiting.response_text = Cow::Borrowed("Should I target branch v2 or main?");
        let captured = Capture::install();
        run_report(case, &case.tasks, &waiting).await;
        let event = captured.only(WRITTEN);
        drop(captured);
        assert_eq!(event.field("state"), Some("question"));
        assert_eq!(report_turns_for(case, &task_id).await.len(), 1);
        return;
    }
    let cp = af_crypto::entropy::Entropy::new()
        .uuid7(case.held.now)
        .expect("uuid");
    let page = af_crypto::entropy::Entropy::new()
        .uuid7(case.held.now)
        .expect("uuid");
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    sqlx::query(
        "INSERT INTO runner.checkpoints \
            (id, thread_id, durable_task_id, fleet_id, workspace_id, generation, owner_run_id, owner_fence, \
             page_ids, upload_budget_bytes, uploaded_bytes, repository, \
             manifest, runtime_env, task_state, expires_at, ready_at, \
             created_at, updated_at) \
         VALUES ($1, $4, $4, $3, $2, 1, $5, $6, ARRAY[$7::uuid], 1024, 0, '', \
             jsonb_build_object('format_version', 1, 'cipher', 'aes-256-gcm', 'logical_bytes', 0, 'entry_count', 0, 'manifest_root', 'root'), \
             jsonb_build_object('toolbox_digest', 'tb'), \
             jsonb_build_object('durable_task_generation', 1, 'stop_generation', 0, 'mode', 'overlay', 'covered_input_sequence', 0, 'effect_watermark', 0), \
             clock_timestamp() + interval '1 hour', \
             clock_timestamp(), now(), now())",
    )
    .bind(&cp)
    .bind(&case.scope.workspace_id)
    .bind(&case.scope.fleet_id)
    .bind(&task_id)
    .bind(&case.held.run_key)
    .bind(case.run().fencing_token.cast_signed())
    .bind(&page)
    .execute(&mut *db)
    .await
    .expect("seed ready checkpoint");
    sqlx::query("UPDATE fleet.tasks SET checkpoint_id = $2, checkpoint_sequence = 1 WHERE id = $1")
        .bind(&task_id)
        .bind(&cp)
        .execute(&mut *db)
        .await
        .expect("attach checkpoint");
    drop(db);
    let req = request(
        case,
        Some(DurableTaskReport {
            durable_task: DecisionDurableTaskVersion {
                durable_task_id: task_id.to_string(),
                generation: 1,
            },
            disposition: DurableTaskDisposition::Continue,
            decision_call_id: None,
            checkpoint_id: Some(cp.to_string()),
            covered_input_sequence: 0,
            effect_watermark: 0,
        }),
    );
    run_report(case, &case.tasks, &req).await;
    assert_eq!(
        case.tasks
            .read(&case.scope, &task_id)
            .await
            .expect("snap")
            .context
            .state,
        DurableTaskState::Ready
    );
    assert_eq!(report_turns_for(case, &task_id).await.len(), 0);
}

#[tokio::test]
async fn test_integration_one_report_turn_per_stop() {
    exercise(verify_done_and_replay).await;
    exercise(verify_preexisting_report_is_reused).await;
    exercise(verify_control_cancel).await;
    exercise(verify_heavy_metering_stops_nothing).await;
    exercise(async |case| verify_question_and_continue(case, true).await).await;
    exercise(async |case| verify_question_and_continue(case, false).await).await;
}
