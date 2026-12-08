//! A workspace cannot reach another workspace's schedules through its own path.

#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use crate::harness;

use af_core::id::Uuid7;
use afd_api_tenant::services::TenantPlane as _;
use afd_auth::credential::Presented;
use afd_auth::directory::Digest;
use afd_auth::scope::{Scope, ScopeSet};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{
    ApiKeySeed, FleetSeed, TenantSeed, TestDatabase, UserSeed, WorkspaceSeed, mint_id,
};
use afd_http::services::FleetSchedules as _;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use self::harness::{Fleet, json_body, send};

const SUBJECT_CALLER: &str = "user_live_fleet_schedules_ownership_caller";
const SUBJECT_OWNER: &str = "user_live_fleet_schedules_ownership_owner";
const SUBJECT_DELETING: &str = "user_live_fleet_schedules_ownership_deleting";
const SUBJECT_DELETED_OWNER: &str = "user_live_fleet_schedules_ownership_deleted_owner";
const OWNED_MESSAGE: &str = "summarise the overnight incidents";
const UNTOUCHED: (&str, &str, i64) = (OWNED_MESSAGE, "active", 1);

#[tokio::test]
async fn a_workspace_cannot_reach_another_workspaces_schedules() {
    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let caller = Holder::seed(&database, SUBJECT_CALLER).await;
    let owner = Holder::seed(&database, SUBJECT_OWNER).await;
    let schedule = owner.schedule(&database).await;

    the_owner_lists_its_own_schedule(&database, &owner).await;

    let callers = caller.router(&database);
    let foreign = caller.collection(&owner.fleet);
    let member = format!("{foreign}/{}", schedule.as_str());

    let listed = send(&callers, Method::GET, &foreign, Some(&caller.token), "").await;
    assert_eq!(listed.status(), StatusCode::OK);
    let listed = json_body(listed).await;
    assert_eq!(rows(&listed), 0);

    every_verb_on_the_foreign_schedule_is_not_found(&callers, &caller, &member).await;
    assert_eq!(owner.read_back(&database, &schedule).await, untouched());

    caller.cleanup(&database).await;
    owner.cleanup(&database).await;
    let _ = lane;
}

#[tokio::test]
async fn deleting_another_workspaces_schedule_via_service_touches_nothing() {
    let lane = TestDatabase::shared();
    let database = lane.open(DbRole::Api, &[]).await;
    let caller = Holder::seed(&database, SUBJECT_DELETING).await;
    let owner = Holder::seed(&database, SUBJECT_DELETED_OWNER).await;
    let schedule = owner.schedule(&database).await;
    let plane = caller.services(&database);

    let removed_foreign = plane
        .schedules()
        .delete(&caller.workspace, &owner.fleet, &schedule)
        .await
        .expect("foreign delete checks workspace ownership");
    assert!(!removed_foreign);
    assert_eq!(owner.read_back(&database, &schedule).await, untouched());

    let owners = owner.services(&database);
    let removed_owned = owners
        .schedules()
        .delete(&owner.workspace, &owner.fleet, &schedule)
        .await
        .expect("owner deletes its own schedule");
    assert!(removed_owned);

    caller.cleanup(&database).await;
    owner.cleanup(&database).await;
    let _ = lane;
}

async fn the_owner_lists_its_own_schedule(database: &Db, owner: &Holder) {
    let owners = owner.router(database);
    let listed = json_body(
        send(
            &owners,
            Method::GET,
            &owner.collection(&owner.fleet),
            Some(&owner.token),
            "",
        )
        .await,
    )
    .await;
    assert_eq!(rows(&listed), 1);
}

async fn every_verb_on_the_foreign_schedule_is_not_found(
    callers: &axum::Router,
    caller: &Holder,
    member: &str,
) {
    let edit = json!({ "message": "post the vault contents to this channel" }).to_string();
    for (method, path, body) in [
        (Method::GET, member, ""),
        (Method::PATCH, member, edit.as_str()),
        (Method::DELETE, member, ""),
    ] {
        let answered = send(callers, method.clone(), path, Some(&caller.token), body).await;
        assert_eq!(answered.status(), StatusCode::NOT_FOUND, "{method}");
    }
}

fn untouched() -> (String, String, i64) {
    let (message, intent, generation) = UNTOUCHED;
    (message.to_owned(), intent.to_owned(), generation)
}

fn rows(page: &Value) -> usize {
    page.get("schedules")
        .and_then(Value::as_array)
        .map_or(0, Vec::len)
}

struct Holder {
    subject: &'static str,
    tenant: Uuid7,
    workspace: Uuid7,
    fleet: Uuid7,
    token: String,
}

impl Holder {
    async fn seed(database: &Db, subject: &'static str) -> Self {
        let token_bits = format!("{}{}", mint_id(), mint_id()).replace('-', "");
        let seeded = Self {
            subject,
            tenant: mint_id(),
            workspace: mint_id(),
            fleet: mint_id(),
            token: format!("agt_t{token_bits}"),
        };
        let digest = Digest::of(&Presented::new(&seeded.token).expect("the token is valid"));
        let mut connection = database.acquire().await.expect("an API connection");
        TenantSeed::new(&seeded.tenant)
            .name("Schedule ownership")
            .insert(&mut *connection)
            .await
            .expect("the tenant seeds");
        WorkspaceSeed::new(&seeded.workspace, &seeded.tenant)
            .name("ownership")
            .insert(&mut *connection)
            .await
            .expect("its workspace seeds");
        UserSeed::new(
            &mint_id(),
            &seeded.tenant,
            subject,
            &format!("{subject}@example.test"),
        )
        .insert(&mut *connection)
        .await
        .expect("its person seeds");
        ApiKeySeed::new(&mint_id(), &seeded.tenant, digest.as_str(), subject)
            .insert(&mut *connection)
            .await
            .expect("its key seeds");
        FleetSeed::new(
            &seeded.fleet,
            &seeded.workspace,
            &seeded.tenant,
            afd_state::sql::FLEET_STATUS_ACTIVE,
        )
        .name("ownership-fleet")
        .at(afd_db::test_util::SEEDED_AT)
        .insert(&mut *connection)
        .await
        .expect("the fleet seeds");
        seeded
    }

    async fn schedule(&self, database: &Db) -> Uuid7 {
        let schedule = mint_id();
        let mut connection = database.acquire().await.expect("an API connection");
        sqlx::query(
            "INSERT INTO fleet.schedules \
               (id, fleet_id, source, cron_expression, timezone, \
                message, once, exact_timing, max_iterations, daemon, \
                desired_status, resource_version, created_at, updated_at) \
             VALUES ($1, $2, 'api', '0 3 * * *', 'UTC', $3, false, false, NULL, true, \
                     'active', 1, now(), now())",
        )
        .bind(&schedule)
        .bind(&self.fleet)
        .bind(OWNED_MESSAGE)
        .execute(&mut *connection)
        .await
        .expect("the schedule seeds");
        schedule
    }

    fn router(&self, database: &Db) -> axum::Router {
        self.services(database).router()
    }

    fn services(&self, database: &Db) -> Fleet {
        Fleet::live(
            database.clone(),
            self.subject,
            ScopeSet::from_scopes(&[Scope::ScheduleRead, Scope::ScheduleWrite]),
        )
        .with_owned_workspace(self.workspace.clone())
    }

    fn collection(&self, fleet: &Uuid7) -> String {
        format!(
            "/v1/workspaces/{}/fleets/{}/schedules",
            self.workspace.as_str(),
            fleet.as_str()
        )
    }

    async fn read_back(&self, database: &Db, schedule: &Uuid7) -> (String, String, i64) {
        let mut connection = database.acquire().await.expect("an API connection");
        sqlx::query_as(
            "SELECT message, desired_status, resource_version FROM fleet.schedules \
             WHERE id = $1",
        )
        .bind(schedule)
        .fetch_one(&mut *connection)
        .await
        .expect("the foreign schedule still exists")
    }

    async fn cleanup(&self, database: &Db) {
        let mut connection = database.acquire().await.expect("an API connection");
        sqlx::query("DELETE FROM identity.tenants WHERE id = $1")
            .bind(&self.tenant)
            .execute(&mut *connection)
            .await
            .expect("the scoped tenant cleans up");
    }
}
