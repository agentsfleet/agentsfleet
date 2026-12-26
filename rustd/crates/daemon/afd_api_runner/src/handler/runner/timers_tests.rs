//! Unit tests for runner timer validation and creation refusal mapping.

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_wire::schedule_verb::{TimerCancelCondition, TimerCreateRequest};
use afd_fleet::run::Standing;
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
#[test]
fn a_timer_fires_at_any_time_the_calendar_holds() {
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
        workspace_id: id("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1023"),
        tenant_id: id("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1024"),
        model: "fixture".to_owned(),
        turn_id: id("0195b4ba-8d3a-7f13-8abc-2b3e1e0c1025"),
        actor: "fixture:operator".to_owned(),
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
