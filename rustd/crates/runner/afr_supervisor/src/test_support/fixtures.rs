//! Decode canned wire bodies before any background task can consume them.

use std::sync::LazyLock;

use af_wire::run::RunPayload;

use crate::test_util::RUN_JSON;

static RUN: LazyLock<RunPayload<'static>> = LazyLock::new(|| decode(RUN_JSON));

fn decode(text: &str) -> RunPayload<'_> {
    serde_json::from_str(text)
        .unwrap_or_else(|failure| panic!("invalid run.json fixture: {failure}"))
}

pub(super) fn validate() {
    LazyLock::force(&RUN);
}

pub(crate) fn payload(run_id: &str, fleet: &str) -> RunPayload<'static> {
    let mut payload = RUN.clone();
    payload.run_id = run_id.to_owned().into();
    payload.event.fleet_id = fleet.to_owned().into();
    payload
}

pub(crate) fn report_body() -> Vec<u8> {
    let run = payload(super::RUN_ID, super::FLEET_ID);
    let ending = crate::report::Ending::Ran {
        output: Box::new(super::answer()),
        first_chunk: None,
    };
    let report = crate::report::report(
        &run,
        &ending,
        &afr_agent::Meter::default(),
        std::time::Duration::ZERO,
        None,
        None,
    );
    serde_json::to_vec(&report).unwrap()
}

/// A complete current assignment for native client boundary tests.
pub(crate) fn healthy() -> crate::test_util::Healthy {
    crate::test_util::Healthy {
        assigned: af_wire::runner::AssignedPolicy {
            durable_tasks_enabled: true,
            decision_model_id: None,
            sandbox_tier: af_wire::runner::SandboxTier::Firecracker,
            network_policy: af_wire::runner::NetworkPolicy::DenyAllEgress,
            registry_allowlist: Vec::new(),
            worker_count: 1,
        },
        interval_ms: 500,
        granted_until: jiff::Timestamp::constant(7, 0),
    }
}
