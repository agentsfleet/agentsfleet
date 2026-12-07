//! Unbounded fleet schedules: a fleet holding 32 schedules admits the 33rd.

use afd_auth::scope::{Scope, ScopeSet};
use http::{Method, StatusCode};
use serde_json::json;

use super::{Fixture, NIGHTLY, create_with, schedules};
use crate::harness::{Fleet, json_body, send};

/// The subject the unbounded schedule case authenticates as.
const SUBJECT_CEILING: &str = "user_live_fleet_schedules_ceiling";
/// The retired per-fleet ceiling that schedules now pass cleanly.
const PRIOR_CEILING: usize = 32;

#[tokio::test]
async fn a_fleet_holding_thirty_two_schedules_admits_one_more() {
    let fixture = Fixture::create(SUBJECT_CEILING).await;
    fixture.seed().await;
    fixture.fill_schedules(PRIOR_CEILING).await;
    let router = Fleet::live(
        fixture.database.clone(),
        SUBJECT_CEILING,
        ScopeSet::from_scopes(&[Scope::ScheduleRead, Scope::ScheduleWrite]),
    )
    .with_owned_workspace(fixture.workspace.clone())
    .router();

    let created = create_with(
        &router,
        &fixture,
        json!({ "cron": NIGHTLY, "message": "thirty-third schedule" }),
    )
    .await;

    assert_eq!(
        created.0,
        StatusCode::CREATED,
        "a fleet holding 32 schedules admits the 33rd without an invented cap"
    );

    let listed = json_body(
        send(
            &router,
            Method::GET,
            &fixture.collection(),
            Some(&fixture.token),
            "",
        )
        .await,
    )
    .await;
    assert_eq!(
        schedules(&listed).len(),
        PRIOR_CEILING + 1,
        "the fleet lists all 33 schedules"
    );

    fixture.cleanup().await;
}
