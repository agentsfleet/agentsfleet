//! Unit tests for runner timer validation and creation refusal mapping.

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_wire::schedule_verb::{TimerCancelCondition, TimerCreateRequest};
use afd_fleet::run::Standing;
use afd_http::handler::Refusal;
use axum::response::IntoResponse as _;
use http::StatusCode;

use super::finish_created;
use super::timers_validate::{validate_create, validate_cron};

#[test]
fn cron_timer_refuses_non_never_cancel_condition() {
    let timer_id =
        Uuid7::parse("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1011").unwrap_or_else(|_| unreachable!());
    let request = TimerCreateRequest {
        fencing_token: 1,
        item_id: Cow::Borrowed("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1012"),
        call_number: 1,
        duration_seconds: None,
        cron_expression: Some(Cow::Borrowed("*/5 * * * *")),
        timezone: None,
        prompt: Cow::Borrowed("check status"),
        timer_condition: Some(TimerCancelCondition::Any),
        cancel_sender_id: None,
        exact_timing: false,
        max_iterations: None,
        daemon: false,
    };
    let now = jiff::Timestamp::constant(1_773_565_470, 0);
    assert!(
        validate_cron(&request, &timer_id, "*/5 * * * *", now)
            .err()
            .is_some()
    );
}

/// The code and the sentence `refusal` answers with.
async fn told(refusal: Refusal) -> (String, String) {
    let body = axum::body::to_bytes(refusal.into_response().into_body(), usize::MAX).await;
    let problem: serde_json::Value = body
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let field = |name| {
        let said = problem.get(name).and_then(serde_json::Value::as_str);
        said.unwrap_or_default().to_owned()
    };
    (field("error_code"), field("detail"))
}

// Value: protects=a caller reads which field of a timer to change, in the words
// it always read; fails_when=a bound is dropped, or its field answers another's
// sentence; seam=the validation every created timer passes.
#[tokio::test]
async fn each_field_out_of_its_bounds_names_itself() {
    const PROMPT: &str = "prompt must hold text, with no NUL";
    let timer_id = id("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1011");
    let now = jiff::Timestamp::constant(1_773_565_470, 0);
    let long = "x".repeat(1_048_577);
    for (prompt, max_iterations, code, detail) in [
        ("", None, "UZ-REQ-001", PROMPT),
        (" \n\u{a0}", None, "UZ-REQ-001", PROMPT),
        ("renew\0", None, "UZ-REQ-001", PROMPT),
        (
            "renew",
            Some(0),
            "UZ-REQ-001",
            "max_iterations must be at least 1",
        ),
        (
            long.as_str(),
            None,
            "UZ-REQ-004",
            af_validate::TEXT_TOO_LONG,
        ),
    ] {
        let request = TimerCreateRequest {
            fencing_token: 1,
            item_id: Cow::Borrowed("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1012"),
            call_number: 1,
            duration_seconds: Some(60),
            cron_expression: None,
            timezone: None,
            prompt: Cow::Borrowed(prompt),
            timer_condition: None,
            cancel_sender_id: None,
            exact_timing: false,
            max_iterations,
            daemon: false,
        };

        let refusal = validate_create(&request, &timer_id, now).err();

        let refusal = refusal.unwrap_or_else(|| unreachable!("{detail}"));
        assert_eq!(told(refusal).await, (code.to_owned(), detail.to_owned()));
    }
}

/// The limit the refusal names is in characters, so a prompt in any script may
/// be as long as any other text the system takes.
#[test]
fn a_prompts_length_is_counted_in_characters() {
    let timer_id = id("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1011");
    let now = jiff::Timestamp::constant(1_773_565_470, 0);
    for (characters, taken) in [(1_048_576, true), (1_048_577, false)] {
        let request = TimerCreateRequest {
            fencing_token: 1,
            item_id: Cow::Borrowed("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1012"),
            call_number: 1,
            duration_seconds: Some(60),
            cron_expression: None,
            timezone: None,
            prompt: Cow::Owned("確".repeat(characters)),
            timer_condition: None,
            cancel_sender_id: None,
            exact_timing: false,
            max_iterations: None,
            daemon: false,
        };

        let validated = validate_create(&request, &timer_id, now);

        assert_eq!(validated.is_ok(), taken, "{characters} characters");
    }
}

/// A timer may be set for any time the calendar holds; past it, the refusal
/// says so.
#[tokio::test]
async fn a_timer_fires_at_any_time_the_calendar_holds() {
    let timer_id = id("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1011");
    let now = jiff::Timestamp::constant(1_773_565_470, 0);
    let year = 366 * 86_400;
    for (seconds, taken) in [
        (0, false),
        (1, true),
        (20 * year, true),
        (9_000 * year, false),
        (u64::MAX, false),
    ] {
        let request = TimerCreateRequest {
            fencing_token: 1,
            item_id: Cow::Borrowed("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1012"),
            call_number: 1,
            duration_seconds: Some(seconds),
            cron_expression: None,
            timezone: None,
            prompt: Cow::Borrowed("renew the certificate"),
            timer_condition: None,
            cancel_sender_id: None,
            exact_timing: false,
            max_iterations: None,
            daemon: false,
        };

        let validated = validate_create(&request, &timer_id, now);

        assert_eq!(validated.is_ok(), taken, "{seconds} seconds");
        let Err(refusal) = validated else { continue };
        let (code, detail) = told(refusal).await;
        assert_eq!(code, "UZ-REQ-001");
        assert_eq!(
            detail,
            "duration_seconds must be at least 1, and end before the year 10000"
        );
    }
}

fn id(text: &str) -> Uuid7 {
    Uuid7::parse(text).unwrap_or_else(|_| unreachable!())
}

/// A write the store refused answers that refusal's own status, whichever
/// kind of timer asked.
#[test]
fn a_refused_create_answers_its_own_status() {
    let run = Standing {
        run_id: id("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1021"),
        lane_id: id("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1022"),
        fleet_id: id("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1022"),
        fleet_name: "fixture-fleet".to_owned(),
        fleet_status: "active".to_owned(),
        workspace_id: id("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1023"),
        tenant_id: id("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1024"),
        model: "fixture".to_owned(),
        turn_id: id("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1025"),
        exchange: Vec::new(),
        actor: "fixture:operator".to_owned(),
        reply: None,
    };
    for (refused, status) in [
        (afd_cron::Refused::Unheld, StatusCode::CONFLICT),
        (afd_cron::Refused::NoSuchFleet, StatusCode::NOT_FOUND),
    ] {
        let answered = finish_created(&run, Err(refused))
            .err()
            .map(|refusal| refusal.into_response().status());
        assert_eq!(answered, Some(status), "{refused:?}");
    }
}
