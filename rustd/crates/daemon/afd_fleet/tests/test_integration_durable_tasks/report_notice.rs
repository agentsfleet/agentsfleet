//! A task its run could not prove complete owes its person a notice, even
//! when the run answered nothing.
use super::{fixture::exercise, report_settlement::request, report_usage::bind};
use std::sync::Arc;

// Value: protects=a stopped task's notice reaches the person when its run
// answered nothing; fails_when=the notice only rewrites an answer already owed
// and a run with no text owes none; why_new=the report owes an answer inside
// its one statement, before the task settlement writes the notice;
// seam=none; no_claim=the notice's wording.
#[tokio::test]
async fn a_notice_is_owed_when_the_run_answered_nothing() {
    exercise(async |case| {
        sqlx::query(
            "UPDATE loops.active_turns SET reply_provider = $2, reply_address = $3 WHERE id = $1",
        )
        .bind(&case.held.turn_id)
        .bind(afd_app::Provider::Slack.id())
        .bind("C0FIXTURE:1700000000.000100")
        .execute(
            &mut *case
                .held
                .fixtures
                .database
                .acquire()
                .await
                .expect("producer"),
        )
        .await
        .expect("the turn asks for its answer on a thread");
        bind(case).await;
        // No task disposition: the run's completion stays unverified, so the
        // task blocks and its notice is the answer.
        let report = af_wire::report::ReportRequest {
            effort_fallback: None,
            artifacts: Vec::new(),
            response_text: std::borrow::Cow::Borrowed(""),
            ..request(case, None)
        };
        let mut plane = case.held.fixtures.plane();
        plane.durable_task_reports = Some(Arc::new(case.tasks.clone()));
        plane
            .report_with(
                &case.held.runner,
                &report,
                af_core::clock::after(case.held.now, crate::report_seed::SLICE),
                None,
                &mut af_observability::verb_span::VerbClock::untimed(),
            )
            .await
            .expect("the report settles");

        let (owed, answered): (Option<String>, String) = sqlx::query_as(
            "SELECT (SELECT o.answer FROM loops.done_app_turns o WHERE o.turn_id = e.id), \
                    e.answer_text FROM loops.done_turns e WHERE e.id = $1",
        )
        .bind(&case.held.turn_id)
        .fetch_one(
            &mut *case
                .held
                .fixtures
                .database
                .acquire()
                .await
                .expect("observer"),
        )
        .await
        .expect("the event reads");
        assert!(
            !answered.is_empty(),
            "the task's notice replaced the empty answer"
        );
        assert_eq!(
            owed.as_deref(),
            Some(answered.as_str()),
            "the notice is owed"
        );
    })
    .await;
}
