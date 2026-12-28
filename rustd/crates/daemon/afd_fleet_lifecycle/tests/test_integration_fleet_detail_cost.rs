//! `Creations::read` folds the fleet row, activity counters, open approval
//! count, triggers, access restrictions (with pending restore gates), and
//! checkout repositories into one read-only `UNION ALL` statement on one pool
//! connection.
#![cfg(feature = "test-util")]
#![expect(clippy::expect_used, reason = "test preconditions fail loudly")]

use af_core::{error_code, id::Uuid7};
use af_crypto::entropy::Entropy;
use af_wire::trigger_verb::TriggerKind;
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{Window, counted_database};
use afd_db::test_util::{FleetSeed, TenantSeed, UserSeed, WorkspaceSeed, mint_id};
use afd_fleet_lifecycle::types::SavedFleet;
use afd_fleet_lifecycle::{Access, Creations, VerifiedMember};
use afd_state::sql::FLEET_STATUS_ACTIVE;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;

struct DetailFixture {
    tenant: Uuid7,
    workspace: Uuid7,
    other_workspace: Uuid7,
    user: Uuid7,
    subject: String,
    fleet: Uuid7,
    gate: Uuid7,
}

async fn seed_identity_and_fleet(db: &Db, fx: &DetailFixture) {
    let mut conn = db.acquire().await.expect("api conn");
    TenantSeed::new(&fx.tenant)
        .name("fleet-detail-cost")
        .insert(&mut *conn)
        .await
        .expect("tenant");
    WorkspaceSeed::new(&fx.workspace, &fx.tenant)
        .name("primary")
        .insert(&mut *conn)
        .await
        .expect("workspace");
    WorkspaceSeed::new(&fx.other_workspace, &fx.tenant)
        .name("other")
        .insert(&mut *conn)
        .await
        .expect("other workspace");
    UserSeed::new(&fx.user, &fx.tenant, &fx.subject, "detail@example.test")
        .insert(&mut *conn)
        .await
        .expect("user");
    FleetSeed::new(&fx.fleet, &fx.workspace, &fx.tenant, FLEET_STATUS_ACTIVE)
        .name("detailed-fleet")
        .insert(&mut *conn)
        .await
        .expect("fleet");
}

async fn seed_fleet_children(db: &Db, owner: &Db, fx: &DetailFixture) {
    let t0 = Timestamp::constant(1_760_000_000, 10_000_000).to_sqlx();
    let t1 = Timestamp::constant(1_760_000_000, 20_000_000).to_sqlx();
    let mut conn = db.acquire().await.expect("api conn");

    sqlx::query(
        "INSERT INTO fleet.triggers \
           (id, fleet_id, workspace_id, trigger_type, source, events, channel, created_at) \
         VALUES \
           ($1, $2, $3, 'webhook', 'linear', ARRAY['Issue'], NULL, $4), \
           ($5, $2, $3, 'mention', 'slack', NULL, 'C123', $6)",
    )
    .bind(mint_id())
    .bind(&fx.fleet)
    .bind(&fx.workspace)
    .bind(t0)
    .bind(mint_id())
    .bind(t1)
    .execute(&mut *conn)
    .await
    .expect("triggers");

    sqlx::query(
        "INSERT INTO fleet.access_restrictions \
           (id, fleet_id, resource_namespace, resource_name, created_at) \
         VALUES \
           ($1, $2, 'vault', 'stripe', $3), \
           ($4, $2, 'vault', 'github', $5)",
    )
    .bind(mint_id())
    .bind(&fx.fleet)
    .bind(t0)
    .bind(mint_id())
    .bind(t1)
    .execute(&mut *conn)
    .await
    .expect("restrictions");

    sqlx::query(
        "INSERT INTO fleet.repositories \
           (id, fleet_id, provider, repository, base_branch, created_at, updated_at) \
         VALUES \
           ($1, $2, 'github', 'acme/alpha', 'main', $3, $3), \
           ($4, $2, 'gitlab', 'group/beta', NULL, $5, $5)",
    )
    .bind(mint_id())
    .bind(&fx.fleet)
    .bind(t0)
    .bind(mint_id())
    .bind(t1)
    .execute(&mut *conn)
    .await
    .expect("repositories");

    sqlx::query(
        "INSERT INTO fleet.approvals \
           (id, workspace_id, fleet_id, approval_type, action_id, tool_name, action_name, \
            summary, detail, evidence, impact, status, resource_namespace, resource_name, \
            created_at, updated_at) \
         VALUES \
           ($1, $2, $3, 'access_restore', $4, 'access_restore', 'restore', \
            'Restore github', 'Needs repo read', '{}'::jsonb, 'medium', 'pending', \
            'vault', 'github', $5, $5)",
    )
    .bind(&fx.gate)
    .bind(&fx.workspace)
    .bind(&fx.fleet)
    .bind(mint_id())
    .bind(t1)
    .execute(&mut *conn)
    .await
    .expect("open approval gate");
    drop(conn);

    let mut owner_conn = owner.acquire().await.expect("owner conn");
    sqlx::query(
        "INSERT INTO fleet.activity_counters \
           (fleet_id, event_count, budget_used_nanos, created_at, updated_at) \
         VALUES ($1, 11, 99000, now(), now())",
    )
    .bind(&fx.fleet)
    .execute(&mut *owner_conn)
    .await
    .expect("counters");
}

fn assert_detail_payload(saved: &SavedFleet, fx: &DetailFixture) {
    assert_eq!(saved.id, fx.fleet);
    assert_eq!(saved.events_processed, "11");
    assert_eq!(saved.budget_used_nanos, "99000");
    assert_eq!(saved.pending_approvals, 1);

    let triggers: Vec<(TriggerKind, &str)> = saved
        .triggers
        .iter()
        .map(|row| (row.trigger_type, row.source.as_str()))
        .collect();
    assert_eq!(
        triggers,
        vec![
            (TriggerKind::Webhook, "linear"),
            (TriggerKind::Mention, "slack"),
        ]
    );

    let restrictions: Vec<(&str, Option<&str>)> = saved
        .access_restrictions
        .iter()
        .map(|row| (row.resource_name.as_str(), row.pending_gate_id.as_deref()))
        .collect();
    assert_eq!(
        restrictions,
        vec![("github", Some(fx.gate.as_str())), ("stripe", None)]
    );

    let repos: Vec<(&str, &str, Option<&str>)> = saved
        .repositories
        .iter()
        .map(|row| {
            (
                row.provider.as_str(),
                row.repository.as_str(),
                row.base_branch.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        repos,
        vec![
            ("github", "acme/alpha", Some("main")),
            ("gitlab", "group/beta", None),
        ]
    );
}

#[tokio::test]
async fn creations_read_folds_all_four_fleet_detail_queries_into_one_statement() {
    let (lane, owner) = counted_database().await;
    let db = lane.open(DbRole::Api, &[]).await;
    let fx = DetailFixture {
        tenant: mint_id(),
        workspace: mint_id(),
        other_workspace: mint_id(),
        user: mint_id(),
        subject: format!("user_detail_{}", mint_id()),
        fleet: mint_id(),
        gate: mint_id(),
    };
    seed_identity_and_fleet(&db, &fx).await;
    seed_fleet_children(&db, &owner, &fx).await;

    let (bus, _server) = afd_bus::test_util::detached().expect("bus");
    let creations = Creations::new(
        db.clone(),
        Entropy::new(),
        afd_turns::Turns::for_tests(db.clone(), bus),
    );
    let access_in = |workspace| Access {
        workspace,
        subject: &fx.subject,
        verified: Some(VerifiedMember {
            user: &fx.user,
            tenant: &fx.tenant,
        }),
    };

    let acq_before = db.acquires();
    let window = Window::open(&owner).await;
    let saved = creations
        .read(access_in(&fx.workspace), &fx.fleet)
        .await
        .expect("fleet reads");
    let ran = window.close().await;

    assert_eq!(db.acquires() - acq_before, 1, "1 pool checkout");
    assert_eq!(
        ran.total(),
        1,
        "Creations::read with verified membership runs 1 UNION ALL SQL statement (stmts={:?})",
        ran.statements()
    );
    assert_detail_payload(&saved, &fx);

    for (ws, target) in [
        (&fx.workspace, mint_id()),
        (&fx.other_workspace, fx.fleet.clone()),
    ] {
        let acq_before = db.acquires();
        let window = Window::open(&owner).await;
        let err = creations
            .read(access_in(ws), &target)
            .await
            .expect_err("absent or foreign fleet is 404");
        let ran = window.close().await;
        assert_eq!(err.code(), error_code::AGENTSFLEET_NOT_FOUND);
        assert_eq!(db.acquires() - acq_before, 1);
        assert_eq!(ran.total(), 1);
    }

    owner.close().await;
    db.close().await;
    lane.cleanup().await;
}
