//! The live approval fixture: one tenant, workspace, fleet, person and gate.
//!
//! Split from `integration_workspace_approvals.rs` at the seam the file cap
//! draws: that file and `integration_workspace_approvals_listing.rs` both seed
//! through it, so it sits beside them rather than inside either.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use af_core::id::Uuid7;
use afd_auth::credential::Presented;
use afd_auth::directory::Digest;
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{
    ApiKeySeed, FleetSeed, SEEDED_TURN, TenantSeed, TestDatabase, TurnSeed, UserSeed,
    WorkspaceSeed, mint_id,
};

use afd_auth::scope::{Scope, ScopeSet};

use crate::harness::{self, Fleet};
use crate::integration_workspace_approvals::SUBJECT;

/// The bearer a signed-in person's browser session presents. A router built
/// `with_dashboard_holding` the fixture's subject accepts it as that person, and
/// only a signed-in person may approve or deny; the fixture's API key may not.
pub(crate) const SESSION: &str = "fixture.header.payload";

/// The seeded gates' expiry: 2100-01-01, far past any run, so no test seeding
/// through it races the expiry sweeper or a locking validity check; no assertion
/// reads it back.
const GATE_EXPIRES_AT: &str = "2100-01-01T00:00:00Z";

pub(crate) struct Fixture {
    lane: TestDatabase,
    pub(crate) database: Db,
    tenant: Uuid7,
    pub(crate) workspace: Uuid7,
    pub(crate) fleet: Uuid7,
    user: Uuid7,
    key: Uuid7,
    pub(crate) gate: Uuid7,
    pub(crate) action: Uuid7,
    event: Uuid7,
    pub(crate) token: String,
    /// The signed-in person this fixture seeds and authenticates as.
    pub(crate) subject: &'static str,
}

impl Fixture {
    pub(crate) async fn create() -> Self {
        Self::create_as(SUBJECT).await
    }

    /// A fixture whose person is `subject`.
    pub(crate) async fn create_as(subject: &'static str) -> Self {
        let lane = TestDatabase::shared();
        let token_bits = format!("{}{}", mint_id(), mint_id()).replace('-', "");
        Self {
            database: lane.open(DbRole::Api, &[]).await,
            tenant: mint_id(),
            workspace: mint_id(),
            fleet: mint_id(),
            user: mint_id(),
            key: mint_id(),
            gate: mint_id(),
            action: mint_id(),
            event: mint_id(),
            token: format!("agt_t{token_bits}"),
            subject,
            lane,
        }
    }

    /// The production router over this fixture's rows and the lane's bus, where
    /// the fixture's person is signed in through [`SESSION`] and also holds the
    /// fixture's API key.
    pub(crate) async fn signed_in(&self) -> axum::Router {
        let scopes = ScopeSet::from_scopes(&Scope::ALL);
        Fleet::live(self.database.clone(), self.subject, scopes)
            .with_owned_workspace(self.workspace.clone())
            .with_dashboard_holding(self.subject, scopes)
            .with_approval_queue(self.database.clone(), harness::bus().await)
            .router()
    }

    pub(crate) async fn seed(&self) {
        let digest = Digest::of(&Presented::new(&self.token).expect("the token is valid"));
        let mut connection = self.database.acquire().await.expect("an API connection");
        TenantSeed::new(&self.tenant)
            .name("Approval live")
            .insert(&mut *connection)
            .await
            .expect("the tenant seeds");
        WorkspaceSeed::new(&self.workspace, &self.tenant)
            .name("approval")
            .insert(&mut *connection)
            .await
            .expect("its workspace seeds");
        UserSeed::new(
            &self.user,
            &self.tenant,
            self.subject,
            "approval-live@example.test",
        )
        .insert(&mut *connection)
        .await
        .expect("its person seeds");
        ApiKeySeed::new(&self.key, &self.tenant, digest.as_str(), self.subject)
            .insert(&mut *connection)
            .await
            .expect("its API key seeds");
        FleetSeed::new(
            &self.fleet,
            &self.workspace,
            &self.tenant,
            afd_state::sql::FLEET_STATUS_ACTIVE,
        )
        .name("approval")
        .at(afd_db::test_util::SEEDED_AT)
        .insert(&mut *connection)
        .await
        .expect("the approval fleet seeds");
        TurnSeed::new(&self.fleet, &self.workspace, &self.event, SEEDED_TURN)
            .insert(&mut *connection)
            .await
            .expect("the gated turn seeds");
        sqlx::query(
            "INSERT INTO fleet.approval_gates \
               (id, fleet_id, workspace_id, action_id, tool_name, action_name, gate_type, \
                proposed_action, evidence, blast_radius, expires_at, resolved_by, status, \
                detail, connection_consent, created_at, updated_at, turn_id) \
             VALUES ($1, $2, $3, $4, 'git', 'push', 'tool', \
                     'open a pull request', '{}', 'one repository', $6::timestamptz, '', \
                     'pending', '', false, '1970-01-01T00:00:00.001Z', \
                     '1970-01-01T00:00:00.001Z', $5)",
        )
        .bind(&self.gate)
        .bind(&self.fleet)
        .bind(&self.workspace)
        .bind(&self.action)
        .bind(&self.event)
        .bind(GATE_EXPIRES_AT)
        .execute(&mut *connection)
        .await
        .expect("the authenticated approval gate seeds");
    }

    /// A second pending gate, later and of another kind.
    ///
    /// One row cannot show a filter narrowing or a page resuming: both look
    /// identical to an unfiltered single-row read.
    pub(crate) async fn seed_second_gate(&self) -> String {
        self.seed_gate("spend", 2).await
    }

    /// One more pending gate, of `kind`, raised `created_at` milliseconds past the
    /// epoch.
    ///
    /// The instant is a parameter because the tie-break needs two rows sharing
    /// one: a cursor that carried only the instant would skip the second, and a
    /// fixture whose rows all differ cannot tell that apart from a correct one.
    pub(crate) async fn seed_gate(&self, kind: &str, created_at: i64) -> String {
        self.seed_gate_for(&self.fleet, kind, created_at).await
    }

    /// The same, under a fleet the caller names.
    pub(crate) async fn seed_gate_for(&self, fleet: &Uuid7, kind: &str, created_at: i64) -> String {
        let second = mint_id();
        let turn = mint_id();
        let mut connection = self.database.acquire().await.expect("an API connection");
        // The gate held a run for a turn, which the approval's continuation resumes.
        TurnSeed::new(fleet, &self.workspace, &turn, SEEDED_TURN)
            .insert(&mut *connection)
            .await
            .expect("the gated turn seeds");
        sqlx::query(
            "INSERT INTO fleet.approval_gates \
               (id, fleet_id, workspace_id, action_id, tool_name, action_name, gate_type, \
                proposed_action, evidence, blast_radius, expires_at, resolved_by, status, \
                detail, connection_consent, created_at, updated_at, turn_id) \
             VALUES ($1, $2, $3, $4, 'stripe', 'charge', $7, \
                     'refund a customer', '{}', 'one account', $6::timestamptz, '', \
                     'pending', '', false, to_timestamp($8::bigint / 1000.0), \
                     to_timestamp($8::bigint / 1000.0), $5)",
        )
        .bind(&second)
        .bind(fleet)
        .bind(&self.workspace)
        .bind(mint_id())
        .bind(&turn)
        .bind(GATE_EXPIRES_AT)
        .bind(kind)
        .bind(created_at)
        .execute(&mut *connection)
        .await
        .expect("the second approval gate seeds");
        second.into()
    }

    /// A second fleet in this workspace, so a fleet filter has something to
    /// exclude rather than merely something to match.
    pub(crate) async fn seed_second_fleet(&self) -> Uuid7 {
        let other = mint_id();
        let mut connection = self.database.acquire().await.expect("an API connection");
        FleetSeed::new(
            &other,
            &self.workspace,
            &self.tenant,
            afd_state::sql::FLEET_STATUS_ACTIVE,
        )
        .name("approval-other")
        .at(afd_db::test_util::SEEDED_AT)
        .insert(&mut *connection)
        .await
        .expect("the second fleet seeds");
        other
    }

    pub(crate) async fn cleanup(self) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        let mut transaction = sqlx::Acquire::begin(&mut *connection)
            .await
            .expect("the cleanup transaction opens");
        sqlx::query("DELETE FROM identity.tenants WHERE id = $1")
            .bind(&self.tenant)
            .execute(&mut *transaction)
            .await
            .expect("the scoped fixture cleans up");
        transaction
            .commit()
            .await
            .expect("the scoped cleanup commits");
        drop(connection);
        drop(self.database);
        self.lane.cleanup().await;
    }
}
