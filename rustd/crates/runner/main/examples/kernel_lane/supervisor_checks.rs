//! Assertions over the real runner's prompt, fenced requests and HTTPS calls.

/// Shared tool, call and field spellings in the fixture.
const POST: &str = "POST";
const FENCING_FIELD: &str = "fencing_token";
/// The item a retried effect names, so the daemon lands it once.
pub(crate) const ITEM_FIELD: &str = "item_id";
/// The call's number in its run, which the item is keyed on.
const CALL_FIELD: &str = "call_number";

use af_wire::paths::{RUN_MEMORY_SUFFIX, RUN_TIMERS_SUFFIX, RUNNER_RUNS};
use afr_supervisor::test_util::{FENCING, RUN_ID};
use libtest_mimic::Failed;
use serde_json::json;

use crate::run::expect;
use crate::supervisor::Observed;
use crate::supervisor_model::{ANSWER, NAME, STEER};
use crate::supervisor_plane::{GRAFANA, Received, SCHEDULE_ID, TOKEN};

fn is_memory(path: &str) -> bool {
    path.strip_prefix(RUNNER_RUNS)
        .and_then(|rest| rest.strip_prefix('/'))
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(_run, suffix)| {
            suffix == RUN_MEMORY_SUFFIX
                || suffix
                    .strip_prefix(RUN_MEMORY_SUFFIX)
                    .is_some_and(|tail| tail.starts_with('/'))
        })
}

pub(crate) fn received<'a>(observed: &'a Observed, suffix: &str) -> Result<&'a Received, Failed> {
    observed
        .received
        .iter()
        .find(|request| request.path.ends_with(suffix))
        .ok_or_else(|| format!("no daemon request ending in {suffix}").into())
}

pub(crate) fn finished(observed: &Observed, preparations: usize) -> Result<(), Failed> {
    expect(
        observed.prepared == preparations,
        format!(
            "{preparations} actual preparations, got {}",
            observed.prepared
        ),
    )?;
    let asked = observed.asked.first().ok_or_else(|| {
        format!(
            "the real loop reaches the model; reports: {:?}",
            observed
                .received
                .iter()
                .filter(|request| is_report(request))
                .collect::<Vec<_>>()
        )
    })?;
    expect(
        asked.instructions.contains(NAME) && asked.user.iter().any(|user| user == STEER),
        format!("the fleet's name and user steer reach the model: {asked:?}"),
    )?;
    let report = report(observed)?;
    expect(
        report.get("outcome") == Some(&json!("processed")),
        format!("processed report, got {report}"),
    )?;
    expect(
        report.to_string().contains(ANSWER),
        "the final model answer reaches the report",
    )?;
    fenced(observed)
}

fn fenced(observed: &Observed) -> Result<(), Failed> {
    for request in &observed.received {
        let mutation = request.path.ends_with("/timers") || request.path.ends_with("/messages");
        if mutation {
            expect(
                request.method == POST
                    && request
                        .path
                        .starts_with(&format!("{RUNNER_RUNS}/{RUN_ID}/")),
                format!("mutation bound to the fixture run: {}", request.path),
            )?;
        }
        if is_report(request) {
            expect(
                request.body.pointer("/request/fencing_token") == Some(&json!(FENCING)),
                "native report retains its run fence",
            )?;
        }
        if mutation || request.method == POST && is_memory(&request.path) {
            expect(
                request.body.get(FENCING_FIELD) == Some(&json!(FENCING)),
                format!("fenced request to {}", request.path),
            )?;
        }
    }
    Ok(())
}

pub(crate) fn grafana_sent(observed: &Observed) -> Result<(), Failed> {
    let [sent] = observed.outbound.as_slice() else {
        return Err(format!("one Grafana request, got {}", observed.outbound.len()).into());
    };
    expect(
        sent.method == hyper::Method::GET && sent.host == GRAFANA && sent.path == "/api/search",
        "Grafana host placeholder resolved",
    )?;
    expect(
        sent.headers
            .get(hyper::header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            == Some(format!("Bearer {TOKEN}").as_str()),
        "only the allowed upstream receives its credential",
    )?;
    expect(
        observed
            .asked
            .iter()
            .all(|asked| !format!("{asked:?}").contains(TOKEN)),
        "model transcript carries no integration credential",
    )
}

pub(crate) fn supervisor_results(observed: &Observed) -> Result<(), Failed> {
    expect(
        observed.output("recall")?.contains("earlier fleet finding"),
        "memory recall reaches the daemon",
    )?;
    expect(
        observed
            .output("message")?
            .contains("posted to the conversation"),
        "the daemon acknowledges the thread message",
    )?;
    schedules_sent(observed)?;
    let capture = observed
        .received
        .iter()
        .position(|request| {
            is_memory(&request.path)
                && request.method == POST
                && request.body.to_string().contains("kernel caller verified")
        })
        .ok_or("stored memory reaches a fenced capture")?;
    let report = observed
        .received
        .iter()
        .position(is_report)
        .ok_or("the runner reports its answer")?;
    expect(
        capture < report,
        "memory capture completes before the final report",
    )?;
    expect(
        observed
            .output("grafana")?
            .contains("grafana fixture dashboard"),
        "the guarded Grafana answer reaches the model",
    )?;
    Ok(())
}

fn schedules_sent(observed: &Observed) -> Result<(), Failed> {
    let timer = received(observed, "/timers")?;
    expect(
        timer.body.get("cron_expression") == Some(&json!("0 9 * * 1")),
        "cron expression forwarded",
    )?;
    expect(
        timer.body.get("timezone") == Some(&json!("Asia/Kolkata")),
        "timer timezone forwarded",
    )?;
    expect(
        observed.output("schedule")?.contains(SCHEDULE_ID),
        "the created timer identifier reaches the model",
    )?;
    let path = format!("{RUNNER_RUNS}/{RUN_ID}/{RUN_TIMERS_SUFFIX}/{SCHEDULE_ID}");
    let cancel = received(observed, &path)?;
    expect(
        cancel.method == "DELETE",
        format!(
            "cancel targets the created timer with DELETE, got {}",
            cancel.method
        ),
    )?;
    expect(
        observed.output("cancel")?.contains("done"),
        "the cancelled timer acknowledgement reaches the model",
    )
}

/// Native reports retain their frame envelope in the shared chronological transcript.
pub(crate) fn is_report(request: &Received) -> bool {
    request.path == af_wire::paths::RUNNER_STREAM
        && request.body.get("type").and_then(serde_json::Value::as_str) == Some("report")
}

pub(crate) fn report(observed: &Observed) -> Result<&serde_json::Value, Failed> {
    observed
        .received
        .iter()
        .find(|request| is_report(request))
        .and_then(|request| request.body.get("request"))
        .ok_or_else(|| "the native runner reports its answer".into())
}
