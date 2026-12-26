//! Every refusal the schedules verbs make before a schedule is touched,
//! one family to a case.
//!
//! Booted as `test_integration_runner_schedules` is; after every case no schedule
//! row was written.
//!
//! Named `test_integration_*` like the rest of the live-service suite; run by
//! `make test-integration`.
#![expect(
    clippy::indexing_slicing,
    reason = "test target: a step indexes the JSON it was answered"
)]

use agentsfleetd::supervisor::Supervisor;
use reqwest::Method;
use serde_json::{Value, json};

use crate::schedules::{Assigned, WEEKLY, itemized};

/// A schedule id no fleet holds.
const UNKNOWN: &str = "0195b4ba-8d3a-7fff-8abc-ffffffffffff";

/// One refusal case: the request, then the status and code it must answer.
type Case = (Method, String, Option<Value>, u16, &'static str);

/// Unheld-run and invalid-body cases against `held`.
fn run_and_body_cases(held: &Assigned) -> Vec<Case> {
    let fence = held.fence;
    let bad = |method, path, body| (method, path, Some(itemized(body)), 400, "UZ-REQ-001");
    vec![
        (
            Method::GET,
            "/v1/runners/me/runs/not-a-run/schedules?fencing_token=1".to_owned(),
            None,
            400,
            "UZ-REQ-001",
        ),
        (
            Method::GET,
            format!("/v1/runners/me/runs/{UNKNOWN}/schedules?fencing_token=1"),
            None,
            404,
            "UZ-RUN-006",
        ),
        (Method::GET, held.path(""), None, 400, "UZ-REQ-001"),
        bad(
            Method::POST,
            held.path(""),
            json!({"fencing_token": fence, "cron": "* * * * * *", "message": "m"}),
        ),
        bad(
            Method::POST,
            held.path(""),
            json!({"fencing_token": fence, "cron": WEEKLY, "message": "m", "fleet_id": "x"}),
        ),
        bad(
            Method::PATCH,
            held.path(&format!("/{UNKNOWN}")),
            json!({"fencing_token": fence, "timezone": "Mars/Olympus"}),
        ),
        bad(
            Method::PATCH,
            held.path(&format!("/{UNKNOWN}")),
            json!({"fencing_token": fence, "desired_status": "deleting"}),
        ),
        bad(
            Method::POST,
            held.path(&format!("/{UNKNOWN}/runs")),
            json!({"fencing_token": fence, "now": true}),
        ),
    ]
}

/// Unheld-schedule and invalid-runs-page cases against `held`.
fn schedule_and_page_cases(held: &Assigned) -> Vec<Case> {
    let fenced_body = itemized(json!({"fencing_token": held.fence}));
    let runs = held.fenced(&format!("/{UNKNOWN}/runs"));
    vec![
        (
            Method::PATCH,
            held.path(&format!("/{UNKNOWN}")),
            Some(fenced_body.clone()),
            404,
            "UZ-SCHED-002",
        ),
        (
            Method::PATCH,
            held.path("/not-a-schedule"),
            Some(fenced_body.clone()),
            400,
            "UZ-REQ-001",
        ),
        (
            Method::POST,
            held.path(&format!("/{UNKNOWN}/runs")),
            Some(fenced_body.clone()),
            404,
            "UZ-SCHED-002",
        ),
        (
            Method::POST,
            held.path("/not-a-schedule/runs"),
            Some(fenced_body),
            400,
            "UZ-REQ-001",
        ),
        (Method::GET, runs.clone(), None, 404, "UZ-SCHED-002"),
        (
            Method::GET,
            format!("{runs}&limit=0"),
            None,
            400,
            "UZ-REQ-001",
        ),
        (
            Method::GET,
            format!("{runs}&starting_after=@@"),
            None,
            400,
            "UZ-REQ-001",
        ),
    ]
}

/// Every refusal across unheld runs, bad bodies, unknown schedules, and bad
/// runs pages answers its status and code while leaving zero schedule rows.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_schedules_refuse_invalid_and_unheld_requests() {
    let mut supervisor = Supervisor::new();
    let held = Box::pin(Assigned::boot(&mut supervisor)).await;
    let all = run_and_body_cases(&held)
        .into_iter()
        .chain(schedule_and_page_cases(&held));
    for (method, path, body, status, code) in all {
        let (answered, refusal) = held.call(method.clone(), &path, body.as_ref()).await;
        assert_eq!(
            (answered, refusal["error_code"].as_str()),
            (status, Some(code)),
            "{method} {path}: {refusal}"
        );
    }
    assert_eq!(held.held(None).await, 0, "no refusal wrote a schedule row");
    held.finish(supervisor).await;
}
