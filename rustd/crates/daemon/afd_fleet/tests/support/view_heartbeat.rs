use std::borrow::Cow;

use af_wire::runner::{HeartbeatRequest, SelftestCheck, SelftestReport};

use super::requests::capable;

pub(crate) fn view_heartbeat() -> HeartbeatRequest<'static> {
    HeartbeatRequest {
        capability_report: Some(capable()),
        selftest: Some(SelftestReport {
            checks: vec![SelftestCheck {
                name: Cow::Borrowed("network policy is applied"),
                ok: true,
                detail: Cow::Borrowed("the egress boundary answered"),
            }],
            all_ok: true,
            sandbox_tier: Cow::Borrowed("firecracker"),
            network_policy: Cow::Borrowed("allow_all"),
        }),
        parked: af_wire::runner::ParkedFleets::default(),
        closing: false,
        host: af_wire::runner::HostFacts::default(),
    }
}
