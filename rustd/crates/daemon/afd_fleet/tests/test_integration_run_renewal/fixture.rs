//! A capable host with one issued runtime run, using the real run store.

use crate::{
    requests,
    seed::{self, Seeded},
    support::Fixtures,
};
use af_core::{clock, id::Uuid7};
use af_wire::runner::{HeartbeatRequest, ParkedFleets};
use afd_fleet::run::Billed;
use jiff::Timestamp;

pub(super) struct Running {
    pub(super) fixtures: Fixtures,
    pub(super) runner: Uuid7,
    pub(super) fleet: Uuid7,
    pub(super) run: Uuid7,
    pub(super) now: Timestamp,
}

impl Running {
    /// A runtime run on the lane's shared database.
    pub(super) async fn create() -> Self {
        Self::issue_on(Fixtures::create().await).await
    }

    async fn issue_on(fixtures: Fixtures) -> Self {
        let Seeded {
            runners: [runner],
            fleet,
            tenant,
            ..
        } = seed::seeded::<1>(&fixtures).await;
        let now = clock::now();
        fixtures
            .runners()
            .heartbeat(
                &runner,
                &HeartbeatRequest {
                    capability_report: Some(requests::capable()),
                    selftest: None,
                    parked: ParkedFleets::default(),
                    closing: false,
                    host: af_wire::runner::HostFacts::default(),
                },
                None,
                now,
            )
            .await
            .expect("host proves its assigned enforcement");
        let runs = fixtures.runs();
        let acquired = seed::select_fleet(&runs, &runner, &fleet)
            .await
            .expect("a fresh affinity is selected");
        let issued = runs
            .issue(
                &runner,
                &acquired,
                Billed {
                    tenant_id: &tenant,
                    posture: seed::POSTURE,
                    provider: seed::PROVIDER,
                    model: seed::MODEL,
                },
                now,
            )
            .await
            .expect("issue reaches Postgres")
            .expect("capacity is available");
        Self {
            fixtures,
            runner,
            fleet,
            run: issued.run_id,
            now,
        }
    }

    pub(super) async fn renew_from_old_request(&self) -> afd_fleet::Result<Option<u32>> {
        let fence = self.fence().await;
        self.fixtures
            .plane()
            .record_usage_report(
                &self.runner,
                &self.run,
                fence,
                &[],
                clock::before(self.now, std::time::Duration::from_millis(10_000)),
            )
            .await
    }

    pub(super) async fn cleanup(self) {
        self.fixtures.cleanup().await;
    }
}
