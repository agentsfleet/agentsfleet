//! Vendor-facing fixture clients never reach a real provider.

use super::*;
use afd_connector::{Connectors, Exchange, Grants, PlatformApp};
use afd_cron::{Fire, Schedules as CronSchedules};

#[expect(
    clippy::disallowed_methods,
    reason = "the fixture connector clients stand in for production's vendor clients and never reach a real provider; a proxy rule and a deadline are not what the router suites prove"
)]
pub(super) fn connectors(database: &Db) -> Connectors {
    Connectors::new(
        PlatformApp::new(vault(database.clone())),
        Grants::new(vault(database.clone()), database.clone(), Entropy::new()),
        Exchange::new(reqwest::Client::new()),
        reqwest::Client::new(),
        database.clone(),
        Entropy::new(),
    )
}

#[expect(
    clippy::disallowed_methods,
    reason = "the fixture Slack client posts only to a loopback or closed port; a proxy rule and a deadline are not what the router suites prove"
)]
pub(crate) fn interjector_at(database: &Db, api_base: String) -> afd_outbound::Interjector {
    afd_outbound::Interjector::new(afd_outbound::SlackPoster::new(
        Grants::new(vault(database.clone()), database.clone(), Entropy::new()),
        reqwest::Client::new(),
        api_base,
    ))
}

pub(super) fn interjector(database: &Db) -> afd_outbound::Interjector {
    interjector_at(database, NOWHERE_SLACK.to_owned())
}

pub(super) fn schedules(database: &Db, ledger: &afd_turns::Turns) -> SchedulePlane {
    SchedulePlane::new(
        CronSchedules::new(database.clone(), Entropy::new()),
        Fire::new(ledger.clone()),
        Entropy::new(),
    )
}

pub(super) fn ingress(database: &Db, ledger: &afd_turns::Turns) -> HarnessIngress {
    HarnessIngress::Unreachable(Box::new(afd_ingress::Ingress::new(
        database.clone(),
        vault(database.clone()),
        ledger.clone(),
    )))
}

pub(super) fn fleets(database: &Db) -> Fleets {
    Fleets::new(database.clone())
}

pub(super) fn dashboard() -> afd_connector::Dashboard {
    afd_connector::Dashboard::parse(FIXTURE_APP_URL).expect("fixture dashboard URL")
}
