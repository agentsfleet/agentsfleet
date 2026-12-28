//! `M265_001` §5 Dimensions 5.2 and 5.3: queued stop reports fold into a live
//! chat run, and a Slack task owes one delivery per report (never on a
//! continuation).

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_wire::{
    durable_task::DurableTaskDisposition,
    report::{Outcome, ReportCheckpoint, ReportRequest, ReportTelemetry},
    usage::RequestLines,
};
use afd_fleet::run::Billed;
use afd_turns::{IncomingTurn, Key, Producer, Reply};

use super::super::{
    fixture::{exercise, id},
    report_settlement::request,
};
use super::{
    fixture::Decisions,
    goal_evidence::{accepted, decided, goal, report},
    stop_reports::{report_turns_for, run_report, start_one_task},
};

const SLACK_ADDRESS: &str = "C0123456789:1733500000.000100";

#[tokio::test]
async fn test_integration_reports_arriving_together_fold_into_one_chat_run() {
    exercise(async |case| {
        let turns = afd_turns::Turns::new(
            case.held.fixtures.database.clone(),
            case.held.fixtures.bus().clone(),
            af_crypto::entropy::Entropy::new(),
        );
        for idx in 1..=3_u64 {
            let key = format!("task-fold-test:{idx}");
            let payload = serde_json::json!({
                "message": format!("Task #{idx} stopped (done)."),
                "kind": "durable_task_report",
            })
            .to_string();
            turns
                .admit(IncomingTurn {
                    producer: Producer::DurableTaskReport,
                    key: Key::Repeated(&key),
                    fleet: &case.scope.fleet_id,
                    workspace: &case.scope.workspace_id,
                    actor: "durable_task_report:fold",
                    event_type: af_wire::turn::TurnKind::Chat,
                    request_json: &payload,
                    reply: Reply::None,
                    sender_id: None,
                })
                .await
                .expect("admit report turn");
        }
        let folded = case
            .held
            .fixtures
            .runs()
            .assign_folds(
                &case.held.runner,
                &case.held.run_key,
                case.run().fencing_token,
                0,
            )
            .await
            .expect("assign folds");
        assert_eq!(folded.inputs.len(), 3);
        assert!(
            folded
                .inputs
                .first()
                .expect("first")
                .text
                .contains("Task #1")
        );
        assert!(
            folded
                .inputs
                .get(2)
                .expect("third")
                .text
                .contains("Task #3")
        );
    })
    .await;
}

async fn settle_chat_report_turn(case: &super::super::fixture::Case, report_turn_id: &Uuid7) {
    let at = af_core::clock::after(case.held.now, crate::report_seed::SLICE);
    let acquired = crate::seed::select_fleet(&case.held.runs, &case.held.runner, &case.held.fleet)
        .await
        .expect("chat head acquired");
    assert_eq!(&acquired.turn_id, report_turn_id);
    let issued = case
        .held
        .runs
        .issue(
            &case.held.runner,
            &acquired,
            Billed {
                tenant_id: &case.held.tenant,
                posture: afd_billing::sql::posture::PLATFORM,
                provider: crate::seed::PROVIDER,
                model: crate::seed::MODEL,
            },
            af_core::clock::after(at, std::time::Duration::from_secs(2)),
        )
        .await
        .expect("issue")
        .expect("chat run issued");
    let chat_report = ReportRequest {
        effort_fallback: None,
        artifacts: Vec::new(),
        folded_through_sequence: None,
        durable_task: None,
        run_id: Cow::Borrowed(issued.run_id.as_str()),
        turn_id: Cow::Borrowed(report_turn_id.as_str()),
        fencing_token: acquired.fence.as_u64(),
        outcome: Outcome::Processed,
        failure_reason: None,
        failure_detail: Cow::Borrowed(""),
        response_text: Cow::Borrowed("Your task finished and the fix is ready."),
        tokens: 0,
        requests: RequestLines::default(),
        telemetry: ReportTelemetry {
            time_to_first_token_ms: 0,
            wall_ms: 500,
            segments: None,
        },
        checkpoint: ReportCheckpoint {
            last_turn_id: Cow::Borrowed(report_turn_id.as_str()),
        },
        tool_calls: None,
        parked_until: None,
        memory: Vec::new(),
        share_overlay: None,
    };
    case.held
        .fixtures
        .plane()
        .report_with(
            &case.held.runner,
            &chat_report,
            af_core::clock::after(at, std::time::Duration::from_secs(10)),
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("chat run settles");
}

#[tokio::test]
async fn test_integration_a_slack_task_owes_one_delivery_per_report() {
    exercise(async |case| {
        let pool = &case.held.fixtures.database;
        sqlx::query("UPDATE loops.active_turns SET reply_provider = 'slack', reply_address = $2 WHERE id = $1")
            .bind(&case.held.turn_id)
            .bind(SLACK_ADDRESS)
            .execute(&mut *pool.acquire().await.expect("db"))
            .await
            .expect("mark slack");
        let fixture = Decisions::create(case).await;
        let task = accepted(&fixture).await;
        let task_id = id(&task.durable_task_id);
        let cont_reply: (Option<String>, Option<String>) = sqlx::query_as(
            "SELECT reply_provider, reply_address FROM loops.active_turns WHERE durable_task_id = $1 AND producer = $2",
        )
        .bind(&task_id)
        .bind(Producer::DurableTaskContinuation.as_str())
        .fetch_one(&mut *pool.acquire().await.expect("db"))
        .await
        .expect("continuation");
        assert_eq!(cont_reply, (None, None));
        sqlx::query("UPDATE loops.active_turns SET reply_provider = NULL, reply_address = NULL WHERE id = $1")
            .bind(&case.held.turn_id)
            .execute(&mut *pool.acquire().await.expect("db"))
            .await
            .expect("clear turn reply");
        let call = decided(&fixture, goal(), &task, |_| {}).await;
        run_report(
            case,
            &fixture.tasks,
            &request(case, Some(report(&task, DurableTaskDisposition::Complete, call))),
        )
        .await;

        let before: i64 = sqlx::query_scalar("SELECT count(*) FROM loops.done_app_turns WHERE fleet_id = $1")
            .bind(&case.scope.fleet_id)
            .fetch_one(&mut *pool.acquire().await.expect("db"))
            .await
            .expect("count");
        assert_eq!(before, 0, "continuation owes zero deliveries");
        sqlx::query("UPDATE loops.threads SET run_expires_at = clock_timestamp() - interval '1 second' WHERE id = $1")
            .bind(&case.scope.fleet_id)
            .execute(&mut *pool.acquire().await.expect("db"))
            .await
            .expect("free chat row");

        let reports = report_turns_for(case, &task_id).await;
        let first_report = reports.first().expect("one report turn");
        assert_eq!(reports.len(), 1);
        assert_eq!(
            (first_report.2.as_deref(), first_report.3.as_deref()),
            (Some("slack"), Some(SLACK_ADDRESS))
        );

        settle_chat_report_turn(case, &first_report.0).await;

        let deliveries: Vec<(Uuid7, String, String)> = sqlx::query_as(
            "SELECT turn_id, provider, destination FROM loops.done_app_turns WHERE fleet_id = $1",
        )
        .bind(&case.scope.fleet_id)
        .fetch_all(&mut *pool.acquire().await.expect("db"))
        .await
        .expect("deliveries");
        assert_eq!(
            deliveries,
            vec![(first_report.0.clone(), "slack".to_owned(), SLACK_ADDRESS.to_owned())]
        );
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}

#[tokio::test]
async fn test_integration_task_question_keeps_its_original_card_and_delivers_once_without_a_chat_run()
 {
    exercise(async |case| {
        let pool = &case.held.fixtures.database;
        let mut db = pool.acquire().await.expect("database");
        sqlx::query("UPDATE loops.active_turns SET reply_provider = 'slack', reply_address = $2 WHERE id = $1")
            .bind(&case.held.turn_id).bind(SLACK_ADDRESS).execute(&mut *db).await.expect("set origin thread");
        let task = start_one_task(case, "slack-question").await;
        case.attach(&task).await;
        // A continuation has no outbound destination. The bound task retained the source's.
        sqlx::query("UPDATE loops.active_turns SET reply_provider = NULL, reply_address = NULL WHERE id = $1")
            .bind(&case.held.turn_id).execute(&mut *db).await.expect("continuation has no destination");

        // A human message beside this notification must remain eligible to run or fold.
        let person = case.turns.admit(IncomingTurn {
            producer: Producer::Steer, key: Key::Unrepeatable, fleet: &case.scope.fleet_id,
            workspace: &case.scope.workspace_id, actor: "steer:operator", event_type: af_wire::turn::TurnKind::Chat,
            request_json: r#"{"message":"Check the other title"}"#, reply: Reply::None, sender_id: None,
        }).await.expect("admit independent steer");

        let mut waiting = request(case, None);
        waiting.outcome = Outcome::Waiting;
        waiting.response_text = Cow::Borrowed("Which title should I keep?");
        run_report(case, &case.tasks, &waiting).await;
        run_report(case, &case.tasks, &waiting).await;

        let reports = report_turns_for(case, &task).await;
        let [report] = <&[_; 1]>::try_from(reports.as_slice()).expect("one report for the task generation");
        let state: (String, bool, bool) = sqlx::query_as(
            "SELECT status, settled_at IS NOT NULL, opened_at IS NULL FROM loops.done_turns WHERE id=$1",
        ).bind(&report.0).fetch_one(&mut *db).await.expect("read notification");
        assert_eq!(state, ("processed".into(), true, true));
        let cards: Vec<(Uuid7, String)> = sqlx::query_as(
            "SELECT turn_id, summary FROM fleet.approvals WHERE fleet_id=$1 AND approval_type='question' AND status='pending'",
        ).bind(&case.scope.fleet_id).fetch_all(&mut *db).await.expect("read answerable cards");
        assert_eq!(cards, vec![(case.held.turn_id.clone(), waiting.response_text.to_string())]);
        let deliveries: Vec<(Uuid7, String, String)> = sqlx::query_as(
            "SELECT turn_id, destination, answer FROM loops.done_app_turns WHERE fleet_id=$1",
        ).bind(&case.scope.fleet_id).fetch_all(&mut *db).await.expect("read outbound");
        assert_eq!(deliveries, vec![(report.0.clone(), SLACK_ADDRESS.into(), waiting.response_text.to_string())]);
        let queued: bool = sqlx::query_scalar("SELECT input_run_id IS NULL FROM loops.active_turns WHERE id=$1")
            .bind(&person.stored.id).fetch_one(&mut *db).await.expect("read user steer");
        assert!(queued);
    }).await;
}
