//! One person, three credentials: the access decision does not ask how they
//! signed in.
//!
//! John owns an account. Bob owns his own and is a member of John's; Carol
//! owns hers and holds nothing of John's. Bob is asked about by a browser
//! session, a CLI credential and an API key in turn, and every answer must be
//! the same — reach, the role it is held with, and the accounts listed. The
//! two things allowed to differ are tested here too: a session's workspace
//! ceiling only ever subtracts, and a key whose creator is gone stays in the
//! account its claim names.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_auth::principal::{PersonCredential, Principal};
use afd_auth::scope::{Scope, ScopeSet};
use afd_db::test_util::mint_id;
use afd_tenant::team::Removal;
use afd_tenant::workspace::Workspaces;
use afd_tenant::workspace::access::{Access, Grant, Role};

use crate::access_lane::{Account, Fixture, held, person};

/// Every class a person can sign in with, unscoped.
const CREDENTIALS: &[PersonCredential] = &[
    PersonCredential::SessionToken {
        workspace_scope: None,
    },
    PersonCredential::CliCredential,
    PersonCredential::TenantApiKey,
];

/// What one credential reaches: Bob's, John's and Carol's workspace, then the
/// accounts held as (tenant, role) in the order read.
type Reach = (Vec<Option<Access>>, Vec<(Uuid7, Role)>);

/// Bob, proven by `credential`, holding `scopes`.
fn bob_by(fixture: &Fixture, credential: &PersonCredential, scopes: ScopeSet) -> Principal {
    person(
        credential.clone(),
        &fixture.bob.tenant,
        &fixture.bob.subject,
        scopes,
    )
}

/// What `principal` reaches across the three people's workspaces.
async fn reach(workspaces: &Workspaces, fixture: &Fixture, principal: &Principal) -> Reach {
    let mut opened = Vec::new();
    for account in [&fixture.bob, &fixture.john, &fixture.carol] {
        opened.push(
            workspaces
                .authorize(principal, &account.workspace)
                .await
                .expect("the access check answers"),
        );
    }
    let accounts = workspaces
        .accounts_of(
            principal
                .person()
                .expect("every credential here is a person"),
        )
        .await
        .expect("the account read answers");
    let held = accounts.map_or_default(|accounts| {
        accounts
            .held
            .iter()
            .map(|account| (account.tenant.clone(), account.role))
            .collect()
    });
    (opened, held)
}

#[tokio::test]
async fn every_person_credential_reaches_the_same_workspaces() {
    let fixture = Fixture::create().await;
    let workspaces = Workspaces::new(fixture.database.clone(), Entropy::new());

    let (session, others) = CREDENTIALS.split_first().expect("three classes");
    let baseline = reach(
        &workspaces,
        &fixture,
        &bob_by(&fixture, session, ScopeSet::EMPTY),
    )
    .await;
    let (opened, held_accounts) = &baseline;
    assert_eq!(
        opened,
        &vec![
            Some(held(&fixture.bob.tenant, &fixture.bob.user, Role::Owner)),
            Some(held(&fixture.john.tenant, &fixture.bob.user, Role::Member)),
            None,
        ],
        "own account as owner, John's as member, Carol's refused"
    );
    assert_eq!(held_accounts.len(), 2, "{held_accounts:?}");
    for expected in [
        (fixture.bob.tenant.clone(), Role::Owner),
        (fixture.john.tenant.clone(), Role::Member),
    ] {
        assert!(
            held_accounts.contains(&expected),
            "{held_accounts:?} lacks {expected:?}"
        );
    }
    for credential in others {
        let bob = bob_by(&fixture, credential, ScopeSet::EMPTY);
        assert_eq!(
            reach(&workspaces, &fixture, &bob).await,
            baseline,
            "{credential:?} must reach what a browser session reaches"
        );
    }
    fixture.cleanup().await;
}

#[tokio::test]
async fn an_api_key_whose_creator_is_gone_is_refused() {
    let fixture = Fixture::create().await;
    let workspaces = Workspaces::new(fixture.database.clone(), Entropy::new());
    // A subject with no user row is refused everywhere (arm C closed).
    let orphan = person(
        PersonCredential::TenantApiKey,
        &fixture.bob.tenant,
        &format!("user_gone_{}", mint_id()),
        ScopeSet::EMPTY,
    );

    let (opened, held_accounts) = reach(&workspaces, &fixture, &orphan).await;
    assert_eq!(
        opened,
        vec![None, None, None],
        "no workspace opens without a local user row"
    );
    assert!(
        held_accounts.is_empty(),
        "no accounts list without a local user row: {held_accounts:?}"
    );
    assert_eq!(
        workspaces
            .tenant_of(&orphan)
            .await
            .expect("the tenant check answers"),
        None,
        "tenant_of refuses a subject with no local user row"
    );
    fixture.cleanup().await;
}

#[tokio::test]
async fn a_removed_member_is_refused_by_every_credential() {
    let fixture = Fixture::create().await;
    let workspaces = Workspaces::new(fixture.database.clone(), Entropy::new());
    let removed = fixture
        .team
        .remove(&fixture.john.tenant, &fixture.bob.user)
        .await
        .expect("a member can be removed");
    assert_eq!(removed, Removal::Removed);

    for credential in CREDENTIALS {
        let bob = bob_by(&fixture, credential, ScopeSet::EMPTY);
        let refused = workspaces
            .authorize(&bob, &fixture.john.workspace)
            .await
            .expect("the access check answers");
        assert_eq!(refused, None, "{credential:?} outlived the membership");
    }
    fixture.cleanup().await;
}

#[tokio::test]
async fn a_platform_operator_who_is_a_member_is_held_as_a_member() {
    let fixture = Fixture::create().await;
    let workspaces = Workspaces::new(fixture.database.clone(), Entropy::new());
    let platform = ScopeSet::from_scopes(&[Scope::WorkspaceAny]);

    for credential in CREDENTIALS {
        let operator = bob_by(&fixture, credential, platform);
        let member = workspaces
            .authorize(&operator, &fixture.john.workspace)
            .await
            .expect("the access check answers");
        assert_eq!(
            member,
            Some(held(&fixture.john.tenant, &fixture.bob.user, Role::Member)),
            "{credential:?}: membership is read before the platform override"
        );
        let crossing = workspaces
            .authorize(&operator, &fixture.carol.workspace)
            .await
            .expect("the access check answers");
        assert_eq!(
            crossing,
            Some(Access {
                tenant: fixture.carol.tenant.clone(),
                user: None,
                grant: Grant::Platform,
            }),
            "{credential:?}: where no membership exists the override still reaches"
        );
    }
    fixture.cleanup().await;
}

#[tokio::test]
async fn a_session_ceiling_wins_over_membership() {
    let fixture = Fixture::create().await;
    let workspaces = Workspaces::new(fixture.database.clone(), Entropy::new());
    let ceiling = scoped_session(&fixture.bob, &fixture.bob.workspace);

    let inside = workspaces
        .authorize(&ceiling, &fixture.bob.workspace)
        .await
        .expect("the access check answers");
    assert_eq!(
        inside,
        Some(held(&fixture.bob.tenant, &fixture.bob.user, Role::Owner))
    );
    let joined = workspaces
        .authorize(&ceiling, &fixture.john.workspace)
        .await
        .expect("the access check answers");
    assert_eq!(
        joined, None,
        "a ceiling subtracts even from an account the person joined"
    );
    fixture.cleanup().await;
}

/// `account`'s browser session, scoped to `workspace` alone.
fn scoped_session(account: &Account, workspace: &Uuid7) -> Principal {
    person(
        PersonCredential::SessionToken {
            workspace_scope: Some(workspace.clone()),
        },
        &account.tenant,
        &account.subject,
        ScopeSet::EMPTY,
    )
}
