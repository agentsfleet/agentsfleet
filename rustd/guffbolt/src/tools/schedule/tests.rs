//! The unified `schedule` tool over a scheduler that records what it asked:
//! one-shot sleep timers, recurring crons, listing, cancellation, and refusals.

#![expect(
    clippy::expect_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use serde_json::{Value, json};

use super::TimerCondition;
use crate::tools::fake::{Asked, Fake};
use crate::tools::outbound::Allowlist;
use crate::tools::{Local, Refusal, ToolsConfig, code};
use crate::{CallRef, Tools};

/// What the fake scheduler answers every call with.
const ANSWER: &str = r#"{"timer_id":"timer-1","fire_at":"2026-10-05T00:05:00Z"}"#;

fn at() -> CallRef {
    CallRef {
        step: 3,
        index: 1,
        call_id: "call-3-1".to_owned(),
    }
}

async fn called(fake: &Fake, arguments: Value) -> crate::ToolOutput {
    let local = Local::new("run-1", std::env::temp_dir(), Allowlist::Any)
        .expect("the temporary directory exists");
    let tools = Tools::builder()
        .with_scheduler(fake)
        .build(&ToolsConfig::new(["schedule"]).expect("a name"))
        .expect("the scheduler is given");
    let at = at();
    tools
        .dispatch("schedule", &arguments, local.context(&at))
        .await
}

#[tokio::test]
async fn one_shot_yields_by_default_and_recurring_keeps_running() {
    let fake = Fake::answering(Ok(ANSWER.to_owned()));

    let one_shot = called(
        &fake,
        json!({
            "duration_seconds": 30,
            "prompt": "check build",
            "timer_condition": "any"
        }),
    )
    .await;
    assert_eq!(
        (one_shot.text.as_str(), one_shot.error_code),
        (ANSWER, None)
    );
    assert!(one_shot.yields_turn(), "one-shot timers yield by default");

    let bg_one_shot = called(
        &fake,
        json!({
            "duration_seconds": 60,
            "prompt": "background reminder",
            "yield_turn": false
        }),
    )
    .await;
    assert!(!bg_one_shot.yields_turn(), "yield_turn=false stays awake");

    let cron = called(
        &fake,
        json!({
            "cron_expression": "0 9 * * 1",
            "timezone": "Asia/Kolkata",
            "prompt": "weekly check",
            "exact_timing": true,
            "max_iterations": 4,
            "persistent": true
        }),
    )
    .await;
    assert_eq!((cron.text.as_str(), cron.error_code), (ANSWER, None));
    assert!(!cron.yields_turn(), "recurring crons stay awake by default");

    let listed = called(&fake, json!({"action": "list"})).await;
    assert_eq!((listed.text.as_str(), listed.error_code), (ANSWER, None));
    assert!(!listed.yields_turn());
    let rest = called(&fake, json!({"action": "list", "starting_after": "page-2"})).await;
    assert_eq!((rest.text.as_str(), rest.error_code), (ANSWER, None));

    let cancelled = called(&fake, json!({"action": "cancel", "timer_id": "timer-1"})).await;
    assert_eq!(
        (cancelled.text.as_str(), cancelled.error_code),
        (ANSWER, None)
    );
    assert!(!cancelled.yields_turn());

    assert_eq!(
        fake.asked(),
        [
            Asked::Create {
                call: at(),
                prompt: "check build".to_owned(),
                duration_seconds: Some(30),
                timer_condition: Some(TimerCondition::Any),
                cancel_sender_id: None,
                cron_expression: None,
                timezone: None,
                exact_timing: false,
                max_iterations: None,
                persistent: false,
            },
            Asked::Create {
                call: at(),
                prompt: "background reminder".to_owned(),
                duration_seconds: Some(60),
                timer_condition: Some(TimerCondition::Never),
                cancel_sender_id: None,
                cron_expression: None,
                timezone: None,
                exact_timing: false,
                max_iterations: None,
                persistent: false,
            },
            Asked::Create {
                call: at(),
                prompt: "weekly check".to_owned(),
                duration_seconds: None,
                timer_condition: None,
                cancel_sender_id: None,
                cron_expression: Some("0 9 * * 1".to_owned()),
                timezone: Some("Asia/Kolkata".to_owned()),
                exact_timing: true,
                max_iterations: Some(4),
                persistent: true,
            },
            Asked::List(None),
            Asked::List(Some("page-2".to_owned())),
            Asked::Cancel("timer-1".to_owned()),
        ]
    );
}

#[tokio::test]
async fn an_empty_answer_reads_done_and_a_refusal_never_yields() {
    let fake = Fake::answering(Ok(String::new()));
    let done = called(&fake, json!({"action": "cancel", "timer_id": "timer-1"})).await;
    let created = called(&fake, json!({"duration_seconds": 10, "prompt": "retry"})).await;
    let refused = called(
        &Fake::answering(Err(Refusal::new(
            code::SCHEDULE_NOT_FOUND,
            "no timer has the id x",
        ))),
        json!({"duration_seconds": 10, "prompt": "retry"}),
    )
    .await;

    assert_eq!((done.text.as_str(), done.error_code), ("done", None));
    assert_eq!((created.text.as_str(), created.error_code), ("done", None));
    assert!(created.yields_turn());
    assert_eq!(refused.error_code, Some(code::SCHEDULE_NOT_FOUND));
    assert!(
        !refused.yields_turn(),
        "a refusal must never yield the turn"
    );
    assert_eq!(refused.text, "[schedule_not_found] no timer has the id x");
}

#[tokio::test]
async fn malformed_arguments_ask_nothing() {
    let fake = Fake::answering(Ok(ANSWER.to_owned()));
    let cases = [
        json!({"prompt": "missing mode"}),
        json!({"prompt": "unexpected id", "duration_seconds": 10, "timer_id": "timer-1"}),
        json!({"prompt": "both", "duration_seconds": 10, "cron_expression": "* * * * *"}),
        json!({"prompt": " ", "duration_seconds": 10}),
        json!({"prompt": "zero", "duration_seconds": 0}),
        json!({"prompt": "missing sender", "duration_seconds": 10, "timer_condition": "sender"}),
        json!({"prompt": "extra sender", "duration_seconds": 10, "timer_condition": "any", "cancel_sender_id": "u-1"}),
        json!({"prompt": "blank cron", "cron_expression": " "}),
        json!({"prompt": "cron with condition", "cron_expression": "0 9 * * 1", "timer_condition": "any"}),
        json!({"prompt": "zero iter", "cron_expression": "0 9 * * 1", "max_iterations": 0}),
        json!({"action": "list", "prompt": "unexpected"}),
        json!({"action": "cancel", "timer_id": "timer-1", "starting_after": "page-2"}),
        json!({"prompt": "cursor", "duration_seconds": 10, "starting_after": "page-2"}),
        json!({"action": "cancel"}),
        json!({"action": "cancel", "timer_id": " "}),
        json!({"action": "cancel", "timer_id": "timer-1", "prompt": "unexpected"}),
        json!({"prompt": "unknown", "duration_seconds": 10, "fleet_id": "x"}),
    ];

    for arguments in cases {
        let output = called(&fake, arguments.clone()).await;
        assert_eq!(
            output.error_code,
            Some(code::INVALID_ARGUMENTS),
            "{arguments}"
        );
        assert!(!output.yields_turn());
    }
    assert_eq!(fake.asked(), []);
}

#[tokio::test]
async fn a_sender_timer_trims_the_sender_id_and_sets_its_wire_condition() {
    let fake = Fake::answering(Ok(ANSWER.to_owned()));
    let output = called(
        &fake,
        json!({
            "duration_seconds": 30,
            "prompt": "check build",
            "timer_condition": "sender",
            "cancel_sender_id": "  u-1  "
        }),
    )
    .await;

    assert_eq!((output.text.as_str(), output.error_code), (ANSWER, None));
    assert!(output.yields_turn());
    assert_eq!(
        fake.asked(),
        [Asked::Create {
            call: at(),
            prompt: "check build".to_owned(),
            duration_seconds: Some(30),
            timer_condition: Some(TimerCondition::Sender),
            cancel_sender_id: Some("u-1".to_owned()),
            cron_expression: None,
            timezone: None,
            exact_timing: false,
            max_iterations: None,
            persistent: false,
        }]
    );
    assert_eq!(TimerCondition::Sender.as_str(), "sender");
}

// Value: protects=a long instruction or a far-off date is the person's to
// choose; fails_when=the tool refuses either for its size; seam=the tool's own
// checks, before the scheduler that knows the text ceiling.
#[tokio::test]
async fn a_long_prompt_and_a_distant_time_are_the_schedulers_to_judge() {
    let fake = Fake::answering(Ok(ANSWER.to_owned()));
    let ten_years = 10 * 366 * 86_400;
    let asked = json!({"duration_seconds": ten_years, "prompt": "確".repeat(100_000)});

    let taken = called(&fake, asked).await;

    assert_eq!(taken.error_code, None, "{}", taken.text);
}
