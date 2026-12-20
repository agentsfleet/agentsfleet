use std::time::Duration;

use af_wire::report::{FailureClass, Outcome};
use afr_agent::{ExecutionResult, Failure, ResultOutcome};

use afr_agent::Meter;
use guffbolt::Usage;

use super::{Ending, narrow, report};
use crate::test_support::{FENCING, FLEET_ID, RUN_ID, answer, payload};

/// Each request line's fresh input, cached input and output.
fn requests(report: &af_wire::report::ReportRequest<'_>) -> Vec<(u32, u32, u32)> {
    report
        .requests
        .0
        .iter()
        .map(|line| {
            (
                line.input_tokens,
                line.cached_input_tokens,
                line.output_tokens,
            )
        })
        .collect()
}

/// A meter that counted `input` fresh, `cached_input` cached and `output`.
fn spent(input: u64, cached_input: u64, output: u64) -> Meter {
    let meter = Meter::default();
    meter.add(Usage {
        input,
        cached_input,
        cache_write: 0,
        cache_write_5m: 0,
        cache_write_1h: 0,
        output,
    });
    meter
}

#[test]
fn a_completed_run_reports_its_answer_tokens_and_timings() {
    let run = payload(RUN_ID, FLEET_ID);
    let ending = Ending::Ran {
        output: Box::new(answer()),
        first_chunk: Some(Duration::from_millis(120)),
    };

    let report = report(
        &run,
        &ending,
        &spent(100, 50, 25),
        Duration::from_secs(2),
        None,
        None,
    );

    assert_eq!(report.outcome, Outcome::Processed);
    assert_eq!(report.failure_reason, None);
    assert_eq!(report.fencing_token, FENCING);
    assert_eq!(report.response_text, "done");
    assert_eq!(report.checkpoint.last_turn_id, run.event.turn_id);
    assert_eq!(
        report.tokens, 8,
        "the history shows what the engine handed back"
    );
    assert_eq!(
        requests(&report),
        [(100, 50, 25)],
        "billing charges each request the meter saw, never the result's sum"
    );
    assert_eq!(report.telemetry.time_to_first_token_ms, 120);
    assert_eq!(report.telemetry.wall_ms, 2_000);
}

/// A finished run maps its non-completed outcomes to their report outcome,
/// failure fields, response text and parkability.
#[test]
fn finished_run_outcomes_report_their_fields_and_parkability() {
    let run = payload(RUN_ID, FLEET_ID);
    let cases = [
        (
            ResultOutcome::Failed(Failure {
                class: Some(FailureClass::PolicyDeny),
                detail: "denied".into(),
            }),
            "done",
            Outcome::FleetError,
            Some(FailureClass::PolicyDeny),
            "denied",
            false,
        ),
        (
            ResultOutcome::Waiting,
            "Ship it?",
            Outcome::Waiting,
            None,
            "",
            false,
        ),
        (
            ResultOutcome::Sleeping,
            "",
            Outcome::Sleeping,
            None,
            "",
            true,
        ),
    ];

    for (result_outcome, content, outcome, failure_reason, failure_detail, parkable) in cases {
        let mut output = answer();
        output.result = ExecutionResult {
            outcome: result_outcome,
            content: content.into(),
            ..output.result
        };
        let ending = Ending::Ran {
            output: Box::new(output),
            first_chunk: None,
        };

        let report = report(&run, &ending, &Meter::default(), Duration::ZERO, None, None);

        assert_eq!(report.outcome, outcome);
        assert_eq!(report.failure_reason, failure_reason);
        assert_eq!(report.failure_detail, failure_detail);
        assert_eq!(report.response_text, content);
        assert_eq!(report.telemetry.time_to_first_token_ms, 0);
        assert_eq!(ending.parkable(), parkable);
    }
}

#[test]
fn a_failed_run_reports_its_class_detail_and_meter_usage() {
    let run = payload(RUN_ID, FLEET_ID);
    let cases = [
        (
            FailureClass::RunnerCrash,
            "the engine broke mid-run",
            spent(7, 2, 3),
            12,
            vec![(7, 2, 3)],
        ),
        (
            FailureClass::StartupPosture,
            "no sandbox",
            Meter::default(),
            0,
            Vec::new(),
        ),
    ];

    for (class, detail, meter, tokens, expected_requests) in cases {
        let ending = Ending::Failed { class, detail };

        let report = report(&run, &ending, &meter, Duration::from_millis(5), None, None);

        assert_eq!(report.outcome, Outcome::FleetError);
        assert_eq!(report.failure_reason, Some(class));
        assert_eq!(report.failure_detail, detail);
        assert_eq!(report.response_text, "");
        assert_eq!(report.tokens, tokens);
        assert_eq!(requests(&report), expected_requests);
    }
}

#[test]
fn a_count_past_the_wire_width_saturates() {
    assert_eq!(narrow(u64::MAX), u32::MAX);
    assert_eq!(narrow(9), 9);
}

/// A run the engine finished, having read messages up to `sequence`.
fn ran_through(sequence: i64) -> Ending {
    let mut output = answer();
    output.folded_through_sequence = Some(sequence);
    Ending::Ran {
        output: Box::new(output),
        first_chunk: None,
    }
}

/// The folded-through sequence a report of `ending` carries.
fn folded_through(ending: &Ending) -> Option<i64> {
    report(
        &payload(RUN_ID, FLEET_ID),
        ending,
        &Meter::default(),
        Duration::ZERO,
        None,
        None,
    )
    .folded_through_sequence
}

#[test]
fn only_a_processed_run_reports_the_last_message_it_read() {
    let mut fleet_failed = answer();
    fleet_failed.folded_through_sequence = Some(7);
    fleet_failed.result.outcome = ResultOutcome::Failed(Failure {
        class: Some(FailureClass::PolicyDeny),
        detail: "denied".into(),
    });
    let cases = [
        ("processed", ran_through(7), Some(7)),
        (
            "cut",
            ran_through(7).cut(FailureClass::RenewalTerminate, "renewal refused"),
            None,
        ),
        (
            "fleet failure",
            Ending::Ran {
                output: Box::new(fleet_failed),
                first_chunk: None,
            },
            None,
        ),
        (
            "never finished",
            Ending::Failed {
                class: FailureClass::RunnerCrash,
                detail: "the engine broke mid-run",
            },
            None,
        ),
    ];

    for (label, ending, expected) in cases {
        assert_eq!(folded_through(&ending), expected, "{label}");
    }
}

#[test]
fn a_stopped_run_reports_stopped_with_its_tokens_and_no_answer() {
    let run = payload(RUN_ID, FLEET_ID);
    let ran = Ending::Ran {
        output: Box::new(answer()),
        first_chunk: Some(Duration::from_millis(120)),
    };
    let ending = ran.stopped();

    let report = report(
        &run,
        &ending,
        &spent(3, 1, 4),
        Duration::from_secs(2),
        None,
        None,
    );

    assert_eq!(report.outcome, Outcome::Stopped);
    assert_eq!(report.failure_reason, None);
    assert_eq!(report.failure_detail, "");
    assert_eq!(report.response_text, "", "a stopped turn gets no answer");
    assert_eq!(report.tokens, answer().result.token_count);
    assert_eq!(report.durable_task, None);
    assert_eq!(report.folded_through_sequence, None);
    assert_eq!(report.telemetry.time_to_first_token_ms, 120);
}

#[test]
fn a_run_stopped_before_it_answered_bills_what_the_meter_saw() {
    let run = payload(RUN_ID, FLEET_ID);
    let ending = Ending::Failed {
        class: FailureClass::RenewalTerminate,
        detail: "the daemon ended the run while it ran",
    }
    .stopped();

    let report = report(
        &run,
        &ending,
        &spent(3, 1, 4),
        Duration::from_secs(2),
        None,
        None,
    );

    assert_eq!(report.outcome, Outcome::Stopped);
    assert_eq!(report.tokens, 8);
    assert_eq!(requests(&report), vec![(3, 1, 4)]);
    assert_eq!(
        ending.clone().stopped(),
        ending,
        "stopping twice changes nothing"
    );
    assert_eq!(
        ending.clone().cut(FailureClass::RenewalTerminate, "cut"),
        ending,
        "a cut after a Stop leaves it stopped"
    );
}
