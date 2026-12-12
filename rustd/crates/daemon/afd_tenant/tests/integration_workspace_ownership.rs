//! Workspace ownership decisions against the migrated schema.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_auth::principal::{PersonCredential, Principal, Runner};
use afd_auth::scope::{Scope, ScopeSet};
use afd_db::config::DbRole;
use afd_db::test_util::{TestDatabase, mint_id};
use afd_tenant::workspace::Workspaces;
use afd_tenant::workspace::access::{Access, Grant, Role};

use crate::access_lane::{held, person};

const SUBJECT: &str = "user_workspace_ownership";
const UNKNOWN_SUBJECT: &str = "user_workspace_ownership_absent";

#[tokio::test]
async fn ownership_preserves_credential_authority_and_platform_override() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    let workspaces = Workspaces::new(fixture.database.clone(), Entropy::new());

    verify_machine_and_terminal_credentials(&workspaces, &fixture).await;
    verify_session_authority(&workspaces, &fixture).await;
    verify_platform_override(&workspaces, &fixture).await;

    fixture.cleanup().await;
}

async fn verify_machine_and_terminal_credentials(workspaces: &Workspaces, fixture: &Fixture) {
    let runner = Principal::Runner(Runner::new(mint_id(), false));
    assert_eq!(
        workspaces
            .authorize(&runner, &fixture.own_workspace)
            .await
            .expect("runner denial is available"),
        None
    );
    assert_eq!(
        workspaces
            .tenant_of(&runner)
            .await
            .expect("runner tenant denial is available"),
        None
    );

    for credential in [
        PersonCredential::TenantApiKey,
        PersonCredential::CliCredential,
    ] {
        let principal = person(credential, &fixture.own_tenant, SUBJECT, ScopeSet::EMPTY);
        assert_eq!(
            workspaces
                .authorize(&principal, &fixture.own_workspace)
                .await
                .expect("owned workspace resolves"),
            Some(held(&fixture.own_tenant, &fixture.own_user, Role::Owner)),
            "a credential owns its own account and nothing it was not given"
        );
        assert_eq!(
            workspaces
                .authorize(&principal, &fixture.other_workspace)
                .await
                .expect("foreign workspace denial resolves"),
            None
        );
        assert_eq!(
            workspaces
                .tenant_of(&principal)
                .await
                .expect("credential tenant resolves"),
            Some(fixture.own_tenant.clone())
        );
    }
}

async fn verify_session_authority(workspaces: &Workspaces, fixture: &Fixture) {
    let confined_elsewhere = person(
        PersonCredential::SessionToken {
            workspace_scope: Some(fixture.other_workspace.clone()),
        },
        &fixture.own_tenant,
        SUBJECT,
        ScopeSet::EMPTY,
    );
    assert_eq!(
        workspaces
            .authorize(&confined_elsewhere, &fixture.own_workspace)
            .await
            .expect("workspace ceiling denial resolves"),
        None
    );

    let session = person(
        PersonCredential::SessionToken {
            workspace_scope: None,
        },
        &fixture.other_tenant,
        SUBJECT,
        ScopeSet::EMPTY,
    );
    assert_eq!(
        workspaces
            .authorize(&session, &fixture.own_workspace)
            .await
            .expect("session workspace resolves"),
        Some(held(&fixture.own_tenant, &fixture.own_user, Role::Owner)),
        "the membership row outranks the stale tenant claim"
    );
    assert_eq!(
        workspaces
            .tenant_of(&session)
            .await
            .expect("session tenant resolves"),
        Some(fixture.own_tenant.clone())
    );

    let claim_only = person(
        PersonCredential::SessionToken {
            workspace_scope: None,
        },
        &fixture.own_tenant,
        UNKNOWN_SUBJECT,
        ScopeSet::EMPTY,
    );
    assert_eq!(
        workspaces
            .authorize(&claim_only, &fixture.own_workspace)
            .await
            .expect("an absent user check resolves"),
        None,
        "a claim with no user row is refused"
    );
    assert_eq!(
        workspaces
            .tenant_of(&claim_only)
            .await
            .expect("an absent user tenant lookup resolves"),
        None,
        "a claim with no user row resolves to no tenant"
    );
}

async fn verify_platform_override(workspaces: &Workspaces, fixture: &Fixture) {
    let platform = ScopeSet::from_scopes(&[Scope::WorkspaceAny]);
    for credential in [
        PersonCredential::SessionToken {
            workspace_scope: None,
        },
        PersonCredential::TenantApiKey,
        PersonCredential::CliCredential,
    ] {
        let stale = person(credential, &fixture.own_tenant, UNKNOWN_SUBJECT, platform);
        assert_eq!(
            workspaces
                .authorize(&stale, &fixture.other_workspace)
                .await
                .expect("the authorization query answers"),
            None,
            "a deleted operator cannot cross into another account"
        );
    }

    let operator = person(
        PersonCredential::SessionToken {
            workspace_scope: None,
        },
        &fixture.own_tenant,
        SUBJECT,
        platform,
    );
    assert_eq!(
        workspaces
            .authorize(&operator, &fixture.other_workspace)
            .await
            .expect("platform override resolves"),
        Some(Access {
            tenant: fixture.other_tenant.clone(),
            user: None,
            grant: Grant::Platform,
        }),
        "a crossing carries no role in the account it reaches"
    );
    assert_eq!(
        workspaces
            .authorize(&operator, &mint_id())
            .await
            .expect("an absent override target resolves"),
        None
    );
}

struct Fixture {
    lane: TestDatabase,
    database: afd_db::Db,
    own_tenant: Uuid7,
    own_user: Uuid7,
    other_tenant: Uuid7,
    own_workspace: Uuid7,
    other_workspace: Uuid7,
}

impl Fixture {
    async fn create() -> Self {
        let lane = TestDatabase::shared();
        Self {
            database: lane.open(DbRole::Api, &[]).await,
            own_tenant: mint_id(),
            own_user: mint_id(),
            other_tenant: mint_id(),
            own_workspace: mint_id(),
            other_workspace: mint_id(),
            lane,
        }
    }

    async fn seed(&self) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        sqlx::query(
            "WITH tenants AS ( \
               INSERT INTO identity.tenants (id, name, created_at) \
               VALUES ($1, 'own', now()), ($2, 'other', now()) \
             ), own_workspace AS ( \
               INSERT INTO identity.workspaces (id, tenant_id, name, created_at) \
               VALUES ($3, $1, 'own', now()) \
             ), other_workspace AS ( \
               INSERT INTO identity.workspaces (id, tenant_id, name, created_at) \
               VALUES ($4, $2, 'other', now()) \
             ), person AS ( \
               INSERT INTO identity.users \
                 (id, home_tenant_id, oidc_subject, email, display_name, created_at) \
               VALUES ($6, $1, $5, 'fixture@example.test', NULL, now()) \
             ) \
             INSERT INTO identity.memberships (id, tenant_id, user_id, role, created_at) \
             VALUES ($7, $1, $6, 'owner', now())",
        )
        .bind(&self.own_tenant)
        .bind(&self.other_tenant)
        .bind(&self.own_workspace)
        .bind(&self.other_workspace)
        .bind(SUBJECT)
        .bind(&self.own_user)
        .bind(mint_id())
        .execute(&mut *connection)
        .await
        .expect("the ownership fixture seeds atomically");
    }

    async fn cleanup(self) {
        let mut connection = self.database.acquire().await.expect("an API connection");
        sqlx::query("DELETE FROM identity.tenants WHERE id IN ($1, $2)")
            .bind(&self.own_tenant)
            .bind(&self.other_tenant)
            .execute(&mut *connection)
            .await
            .expect("the ownership fixture cleans up");
        drop(connection);
        drop(self.database);
        self.lane.cleanup().await;
    }
}
