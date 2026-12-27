//! A capability report past its bounds is ignored, and the beat still lands.

#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use std::borrow::Cow;

use af_core::error_code;
use af_core::id::Uuid7;
use af_core::test_util::trace::Capture;
use af_wire::runner::{HeartbeatRequest, HostFacts, SelftestCheck, SelftestReport};
use serde_json::json;

use super::{
    EVENT_LIVENESS_WRITE, bounded_report, cordon, host::HostColumns, refuse_selftest, report,
};
use crate::bounds::DETAIL_SELFTEST_UNBOUNDED;
use crate::error::{rejected, runner_vanished};

/// The runner every logged line names.
const RUNNER: &str = "0195b4ba-8d3a-7f13-8abc-2b3e1e0bb010";

/// A beat body as a runner sends it, reporting room for `sandboxes_max`.
fn beat_body(sandboxes_max: u64) -> String {
    json!({
        "capability_report": {
            "engine": "firecracker",
            "isolation": "hardware_vm",
            "kvm": "usable",
            "sandboxes_max": sandboxes_max,
        },
        "selftest": null,
        "parked": [],
        "closing": false,
        "host": {},
    })
    .to_string()
}

/// Whether the beat parsed AND its report would be reconciled.
fn reported(sandboxes_max: u64) -> bool {
    let body = beat_body(sandboxes_max);
    let beat: HeartbeatRequest<'_> =
        serde_json::from_str(&body).expect("an out-of-bounds report still parses as a beat");
    bounded_report(&beat).is_some()
}

#[test]
fn test_capability_report_out_of_bounds_is_ignored() {
    assert!(reported(2));
    // Room for no sandbox: the beat parses and lands, the report is not one.
    assert!(!reported(0));
    assert!(!reported(u64::from(i32::MAX.unsigned_abs()) + 1));
}

/// A refused verdict is logged with the refusal's own sentence: the code is
/// the line's `error_code` already, so the reason does not repeat it.
#[test]
fn a_refused_selftest_reason_is_the_refusal_sentence() {
    let capture = Capture::install();
    let runner = Uuid7::parse(RUNNER).expect("a canonical identifier");

    refuse_selftest(&runner, &rejected(DETAIL_SELFTEST_UNBOUNDED));

    let logged = capture.only("selftest_verdict_refused");
    assert_eq!(logged.field("reason"), Some(DETAIL_SELFTEST_UNBOUNDED));
    assert_eq!(
        logged.field("error_code"),
        Some(error_code::INVALID_REQUEST.as_str())
    );
    assert_eq!(logged.field("runner_id"), Some(RUNNER));
}

#[test]
fn an_unattempted_beat_step_reason_carries_no_code_prefix() {
    let capture = Capture::install();
    let runner = Uuid7::parse(RUNNER).expect("a canonical identifier");

    report(EVENT_LIVENESS_WRITE, &runner, &runner_vanished());

    let logged = capture.only(EVENT_LIVENESS_WRITE);
    logged.assert_uncoded_reason();
    assert_eq!(
        logged.field("error_code"),
        Some(error_code::INTERNAL_OPERATION_FAILED.as_str())
    );
    assert_eq!(
        logged.field("cause_error_code"),
        Some(runner_vanished().code().as_str())
    );
}

fn refusal_event_count(capture: &Capture) -> usize {
    capture
        .events()
        .iter()
        .filter(|e| e.field("event") == Some("runner_host_facts_refused"))
        .count()
}

#[test]
fn host_columns_validate_and_commit_logs_only_new_refusals() {
    let refused = super::RefusedFacts::default();
    let runner = Uuid7::parse(RUNNER).expect("a canonical identifier");
    let valid = HostFacts {
        cpu_count: Some(4),
        memory_bytes: Some(8_589_934_592),
        free_disk_bytes: Some(42_949_672_960),
    };
    let parsed = HostColumns::validate(valid).expect("valid host facts");
    assert_eq!(
        parsed,
        HostColumns {
            cpus: Some(4),
            memory: Some(8_589_934_592),
            free_disk: Some(42_949_672_960),
        }
    );

    let invalid = HostFacts {
        cpu_count: Some(0),
        memory_bytes: None,
        free_disk_bytes: None,
    };
    let err = HostColumns::validate(invalid).expect_err("zero cpu_count is out of bounds");
    let capture = Capture::install();
    assert_eq!(
        HostColumns::commit(&refused, &runner, Err(err.clone())),
        HostColumns::default()
    );
    assert_eq!(
        HostColumns::commit(&refused, &runner, Err(err.clone())),
        HostColumns::default()
    );
    assert_eq!(
        refusal_event_count(&capture),
        1,
        "identical consecutive refusals log once"
    );
    assert_eq!(HostColumns::commit(&refused, &runner, Ok(parsed)), parsed);
    assert_eq!(
        HostColumns::commit(&refused, &runner, Err(err)),
        HostColumns::default()
    );
    assert_eq!(
        refusal_event_count(&capture),
        2,
        "valid facts clear refusal tracking so a later refusal logs again"
    );
}

#[test]
fn beat_inputs_healthy_checks_closing_capability_and_selftest_bounds() {
    assert!(cordon::beat_inputs_healthy(&super::NO_REPORT, None));

    let closing = HeartbeatRequest {
        closing: true,
        ..super::NO_REPORT
    };
    assert!(!cordon::beat_inputs_healthy(&closing, None));

    let bad_cap_body = beat_body(0);
    let bad_cap: HeartbeatRequest<'_> = serde_json::from_str(&bad_cap_body).expect("parse beat");
    assert!(!cordon::beat_inputs_healthy(
        &bad_cap,
        bounded_report(&bad_cap)
    ));

    let good_cap_body = beat_body(2);
    let good_cap: HeartbeatRequest<'_> = serde_json::from_str(&good_cap_body).expect("parse beat");
    assert!(cordon::beat_inputs_healthy(
        &good_cap,
        bounded_report(&good_cap)
    ));

    let bad_selftest = HeartbeatRequest {
        selftest: Some(SelftestReport {
            checks: vec![SelftestCheck {
                name: Cow::Borrowed("probe"),
                ok: false,
                detail: Cow::Borrowed("failed"),
            }],
            all_ok: true,
            sandbox_tier: Cow::Borrowed("firecracker"),
            network_policy: Cow::Borrowed("allow_all"),
        }),
        ..super::NO_REPORT
    };
    assert!(!cordon::beat_inputs_healthy(&bad_selftest, None));
    assert!(cordon::healthy(
        &super::NO_REPORT,
        None,
        crate::reconcile::Verdict::Healthy
    ));
    assert!(!cordon::healthy(
        &super::NO_REPORT,
        None,
        crate::reconcile::Verdict::Degraded { reason: "failed" }
    ));
    assert!(!cordon::healthy(
        &closing,
        None,
        crate::reconcile::Verdict::Healthy
    ));
}
