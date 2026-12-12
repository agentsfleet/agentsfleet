//! Grant-card ownership, release, and rollback against the real schema.
#![expect(clippy::expect_used, reason = "test preconditions must fail loudly")]

use crate::grant_lane::{GITHUB, SENTRY, ask, grants, only_card};
use crate::lane::{Lane, NOW, mint};
use afd_approval::{Decision, GrantKind, Requested, Wanted};
use afd_turns::view::{History, stop::Stop};

const INDEX: &str = "uq_approval_gates_open_integration_grant_id";

/// `(total_cards, open_cards_with_grant, all_cards_with_grant)` on the lane's fleet.
async fn counts(lane: &Lane) -> (i64, i64, i64) {
    sqlx::query_as(
        "SELECT COUNT(*), COUNT(*) FILTER (WHERE resolved_at IS NULL AND integration_grant_id IS NOT NULL), \
         COUNT(integration_grant_id) FROM fleet.approval_gates WHERE fleet_id = $1",
    )
    .bind(&lane.fleet)
    .fetch_one(&mut *lane.pool.acquire().await.expect("connection"))
    .await
    .expect("card counts")
}

/// Two names, two grants, two cards: the active reference is per grant.
#[tokio::test]
async fn each_name_holds_its_own_active_card() {
    let lane = Lane::isolated().await;
    let turn = lane.asking_turn().await;
    let first = ask(&lane, SENTRY, GrantKind::Secret, None, &turn).await;
    let second = ask(&lane, GITHUB, GrantKind::Integration, None, &turn).await;
    assert!(matches!(first, Requested::Raised { .. }), "{first:?}");
    assert!(matches!(second, Requested::Raised { .. }), "{second:?}");
    assert_eq!(counts(&lane).await, (2, 2, 2));
}

#[tokio::test]
async fn a_second_active_reference_is_refused_by_the_database() {
    let lane = Lane::isolated().await;
    let turn = lane.asking_turn().await;
    ask(&lane, SENTRY, GrantKind::Secret, None, &turn).await;
    let failure = sqlx::query(
        "INSERT INTO fleet.approval_gates
        (id, fleet_id, workspace_id, action_id, tool_name, action_name, gate_type,
         proposed_action, evidence, blast_radius, expires_at, status,
         detail, connection_consent, created_at, updated_at, turn_id, integration_grant_id)
        SELECT $2, fleet_id, workspace_id, $3, tool_name, action_name, gate_type,
         proposed_action, evidence, blast_radius, expires_at, status,
         detail, connection_consent, created_at, updated_at, turn_id, integration_grant_id
        FROM fleet.approval_gates WHERE fleet_id = $1",
    )
    .bind(&lane.fleet)
    .bind(mint())
    .bind(mint())
    .execute(&mut *lane.pool.acquire().await.expect("connection"))
    .await
    .expect_err("duplicate active reference must collide");
    assert_eq!(
        failure
            .as_database_error()
            .and_then(sqlx::error::DatabaseError::constraint),
        Some(INDEX)
    );
}

/// An answer closes the open slot while preserving `grant_id` on history; a
/// later ask after an approval is covered, and after a denial raises anew.
#[tokio::test]
async fn resolutions_release_the_active_reference_and_keep_history() {
    for (decision, after) in [
        (Decision::Approved, (1, 0, 1)),
        (Decision::Denied, (2, 1, 2)),
    ] {
        let lane = Lane::isolated().await;
        let turn = lane.asking_turn().await;
        ask(&lane, SENTRY, GrantKind::Secret, None, &turn).await;
        let card = only_card(&lane).await;
        lane.inbox
            .resolve(
                card.action.as_str(),
                decision,
                "fixture",
                "",
                Some(lane.fleet.as_str()),
            )
            .await
            .expect("resolution");
        assert_eq!(counts(&lane).await, (1, 0, 1), "{decision:?}");

        let again = lane.asking_turn().await;
        let outcome = ask(&lane, SENTRY, GrantKind::Secret, None, &again).await;

        let expected_raise = decision == Decision::Denied;
        assert_eq!(
            matches!(outcome, Requested::Raised { .. }),
            expected_raise,
            "{decision:?}: {outcome:?}"
        );
        assert_eq!(counts(&lane).await, after, "{decision:?}");
    }
}

/// A Stop closes its turn's card without an answer, preserving `grant_id` while
/// freeing the partial unique slot so the next turn's ask raises a new card.
#[tokio::test]
async fn a_stopped_turns_card_releases_its_grant() {
    let lane = Lane::isolated().await;
    let turn = lane.queued_turn().await;
    ask(&lane, SENTRY, GrantKind::Secret, None, &turn).await;
    assert_eq!(counts(&lane).await, (1, 1, 1));

    let stopped = History::new(lane.pool.clone())
        .stop(&lane.workspace, &lane.fleet, &turn)
        .await
        .expect("Stop's statement")
        .expect("the turn is the fleet's");
    assert!(
        matches!(stopped.stop, Stop::Cancelled { approvals: 1, .. }),
        "Stop closes the turn's card: {:?}",
        stopped.stop
    );
    assert_eq!(counts(&lane).await, (1, 0, 1));

    let again = lane.queued_turn().await;
    let outcome = ask(&lane, SENTRY, GrantKind::Secret, None, &again).await;
    assert!(matches!(outcome, Requested::Raised { .. }), "{outcome:?}");
    assert_eq!(counts(&lane).await, (2, 1, 2));
}

#[tokio::test]
async fn a_card_insert_failure_rolls_back_the_new_grant() {
    let lane = Lane::isolated().await;
    let turn = lane.asking_turn().await;
    let result = grants(&lane)
        .request(
            &mint(),
            &lane.fleet,
            Wanted {
                name: SENTRY,
                kind: GrantKind::Secret,
                scope: None,
                redirect: None,
                turn: &turn,
                call: None,
                connection_consent: false,
            },
            NOW,
        )
        .await;
    assert!(
        result.is_err(),
        "nonexistent workspace must refuse the card"
    );
    assert_eq!(counts(&lane).await, (0, 0, 0));
    let grants: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM connector.integration_grants WHERE fleet_id = $1")
            .bind(&lane.fleet)
            .fetch_one(&mut *lane.pool.acquire().await.expect("connection"))
            .await
            .expect("grant count");
    assert_eq!(grants, 0, "card failure must not leave an orphan grant");
}

async fn seed_analyzed_gates(connection: &mut sqlx::PgConnection) -> af_core::id::Uuid7 {
    let (tenant, workspace, fleet, grant_id) = (mint(), mint(), mint(), mint());
    afd_db::test_util::TenantSeed::new(&tenant)
        .insert(&mut *connection)
        .await
        .expect("tenant");
    afd_db::test_util::WorkspaceSeed::new(&workspace, &tenant)
        .insert(&mut *connection)
        .await
        .expect("workspace");
    afd_db::test_util::FleetSeed::new(&fleet, &workspace, &tenant, "active")
        .insert(&mut *connection)
        .await
        .expect("fleet");
    sqlx::query(
        "INSERT INTO connector.integration_grants \
         (id, fleet_id, service, grant_type, status, requested_reason, created_at, updated_at) \
         VALUES ($1, $2, 'sentry', 'secret', 'pending', 'test', now(), now())",
    )
    .bind(&grant_id)
    .bind(&fleet)
    .execute(&mut *connection)
    .await
    .expect("grant row");
    sqlx::query(
        "INSERT INTO fleet.approval_gates \
         (id, fleet_id, workspace_id, integration_grant_id, action_id, tool_name, action_name, gate_type, \
          proposed_action, evidence, blast_radius, expires_at, status, detail, \
          connection_consent, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, 'sentry', 'sentry', 'integration_grant', \
                 'ask', '{}'::jsonb, 'workspace', now() + interval '1 hour', \
                 'pending', '', false, now(), now())",
    )
    .bind(mint())
    .bind(&fleet)
    .bind(&workspace)
    .bind(&grant_id)
    .bind(mint())
    .execute(&mut *connection)
    .await
    .expect("open grant gate");
    sqlx::query(
        "INSERT INTO fleet.approval_gates \
         (id, fleet_id, workspace_id, action_id, tool_name, action_name, gate_type, \
          proposed_action, evidence, blast_radius, expires_at, status, detail, \
          connection_consent, created_at, updated_at) \
         SELECT uuidv7(), $1, $2, uuidv7(), 'shell', 'check', 'confirm', \
                'check', '{}'::jsonb, 'workspace', now() + interval '1 hour', \
                'pending', '', false, now(), now() \
         FROM generate_series(1, 1000)",
    )
    .bind(&fleet)
    .bind(&workspace)
    .execute(&mut *connection)
    .await
    .expect("seed open gates");
    sqlx::query("ANALYZE fleet.approval_gates")
        .execute(&mut *connection)
        .await
        .expect("owner analyze succeeds");
    grant_id
}

/// `M265_002` Dimension 4.3 (`S11`): proves Postgres naturally plans open-card
/// lookups on `uq_approval_gates_open_grant_id` and grant lookups/cascades on
/// `idx_approval_gates_grant_id` once `ANALYZE` populates planner statistics.
#[tokio::test]
async fn grant_id_queries_use_open_and_cascade_indexes() {
    let database = afd_db::test_util::TestDatabase::create().await;
    let owner = database.open(afd_db::config::DbRole::Migrator, &[]).await;
    afd_db::Migrator::new()
        .run(&owner)
        .await
        .expect("isolated db migrates");
    let mut connection = owner.acquire().await.expect("owner connection");
    let grant_id = seed_analyzed_gates(&mut connection).await;

    let open_plan: Vec<String> = sqlx::query_scalar(
        "EXPLAIN (ANALYZE, BUFFERS) SELECT id FROM fleet.approval_gates \
         WHERE integration_grant_id = $1 AND resolved_at IS NULL",
    )
    .bind(&grant_id)
    .fetch_all(&mut *connection)
    .await
    .expect("explain open grant lookup");
    let cascade_plan: Vec<String> = sqlx::query_scalar(
        "EXPLAIN (ANALYZE, BUFFERS) SELECT id FROM fleet.approval_gates WHERE integration_grant_id = $1",
    )
    .bind(&grant_id)
    .fetch_all(&mut *connection)
    .await
    .expect("explain grant cascade lookup");
    drop(connection);
    owner.close().await;
    database.cleanup().await;

    let open_text = open_plan.join("\n");
    assert!(
        (open_text.contains("uq_approval_gates_open_integration_grant_id")
            || open_text.contains("idx_approval_gates_integration_grant_id"))
            && open_text.contains("Index Cond: (integration_grant_id =")
            && !open_text.contains("Rows Removed by Filter"),
        "open-card lookup must probe integration_grant_id index without filtering:\n{open_text}"
    );
    let cascade_text = cascade_plan.join("\n");
    assert!(
        cascade_text.contains("idx_approval_gates_integration_grant_id")
            && cascade_text.contains("Index Cond: (integration_grant_id =")
            && !cascade_text.contains("Rows Removed by Filter"),
        "grant lookup/cascade must probe integration_grant_id index without filtering:\n{cascade_text}"
    );
}
