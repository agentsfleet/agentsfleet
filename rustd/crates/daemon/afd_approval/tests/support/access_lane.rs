//! Shared helpers for access-restriction, access-restore, and fleet-repository suites.
#![expect(
    clippy::expect_used,
    reason = "test support: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_api_wire::approval::GATE_TYPE_ACCESS_RESTORE;
use afd_approval::{
    AccessRestrictions, Decision, FleetRepositories, Requested, Resolution, ResourceKind,
    RestoreOutcome, RestrictOutcome, Wanted,
};
use jiff::Timestamp;
use serde_json::Value;

use crate::lane::{Lane, NOW};

/// Connected workspace app example.
pub(crate) const GITHUB: &str = "github";

/// Workspace static secret example.
pub(crate) const SENTRY: &str = "sentry";

/// Workspace MCP server slug example.
pub(crate) const NOTION_MCP: &str = "notion-mcp";

/// Human actor who restricts/restores/resolves in tests.
pub(crate) const REVIEWER: &str = "human:reviewer";

/// The restriction store over the lane's pool.
pub(crate) fn restrictions(lane: &Lane) -> AccessRestrictions {
    AccessRestrictions::new(lane.pool.clone(), Entropy::new())
}

/// The repository store over the lane's pool.
pub(crate) fn repositories(lane: &Lane) -> FleetRepositories {
    FleetRepositories::new(lane.pool.clone(), Entropy::new())
}

/// Restricts `(namespace, name)` on the lane's fleet.
pub(crate) async fn restrict(lane: &Lane, namespace: &str, name: &str) -> RestrictOutcome {
    restrictions(lane)
        .restrict(&lane.workspace, &lane.fleet, namespace, name, REVIEWER, NOW)
        .await
        .expect("restrict must succeed")
}

/// Restores `restriction_id` on the lane's fleet through the inbox.
pub(crate) async fn restore(lane: &Lane, restriction_id: &Uuid7) -> RestoreOutcome {
    restrictions(lane)
        .restore(
            &lane.workspace,
            &lane.fleet,
            restriction_id,
            REVIEWER,
            &lane.inbox,
        )
        .await
        .expect("restore must succeed")
}

/// Asks to restore `name` of `kind` on the lane's fleet from `turn`.
pub(crate) async fn ask_restore(
    lane: &Lane,
    name: &str,
    kind: ResourceKind,
    turn: &Uuid7,
) -> Requested {
    restrictions(lane)
        .request_restore(
            &lane.workspace,
            &lane.fleet,
            Wanted {
                name,
                kind,
                hosts: &[],
                turn,
                call: None,
            },
            NOW,
        )
        .await
        .expect("request_restore must succeed")
}

/// Answers the card for `action` on the lane's fleet.
pub(crate) async fn answer(lane: &Lane, action: &Uuid7, decision: Decision) -> Resolution {
    lane.inbox
        .resolve(
            action.as_str(),
            decision,
            REVIEWER,
            "",
            Some(lane.fleet.as_str()),
        )
        .await
        .expect("resolve must succeed")
}

/// Count of active restrictions on the lane's fleet.
pub(crate) async fn restriction_count(lane: &Lane) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM fleet.access_restrictions WHERE fleet_id = $1")
        .bind(&lane.fleet)
        .fetch_one(&mut *lane.connection().await)
        .await
        .expect("restriction count")
}

/// Whether `(namespace, name)` is currently restricted on the lane's fleet.
pub(crate) async fn is_restricted(lane: &Lane, namespace: &str, name: &str) -> bool {
    sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM fleet.access_restrictions
             WHERE fleet_id = $1 AND resource_namespace = $2 AND resource_name = $3
        )",
    )
    .bind(&lane.fleet)
    .bind(namespace)
    .bind(name)
    .fetch_one(&mut *lane.connection().await)
    .await
    .expect("is_restricted")
}

/// One `access_restore` card on the fleet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Card {
    pub(crate) gate: Uuid7,
    pub(crate) action: Uuid7,
    pub(crate) turn: Option<Uuid7>,
    pub(crate) resource_namespace: Option<String>,
    pub(crate) resource_name: Option<String>,
    pub(crate) evidence: Value,
    pub(crate) status: String,
    pub(crate) resolved_at: Option<Timestamp>,
}

#[derive(sqlx::FromRow)]
struct CardRow {
    id: Uuid7,
    action_id: Uuid7,
    turn_id: Option<Uuid7>,
    resource_namespace: Option<String>,
    resource_name: Option<String>,
    evidence: String,
    status: String,
    resolved_at: Option<jiff_sqlx::Timestamp>,
}

/// Every `access_restore` card on the lane's fleet, oldest first.
pub(crate) async fn cards(lane: &Lane) -> Vec<Card> {
    let rows: Vec<CardRow> = sqlx::query_as(
        "SELECT id, action_id, turn_id, resource_namespace, resource_name,
                evidence::text AS evidence, status, resolved_at
           FROM fleet.approvals
          WHERE fleet_id = $1 AND approval_type = $2
          ORDER BY created_at, id",
    )
    .bind(&lane.fleet)
    .bind(GATE_TYPE_ACCESS_RESTORE)
    .fetch_all(&mut *lane.connection().await)
    .await
    .expect("cards readable");
    rows.into_iter()
        .map(|row| Card {
            gate: row.id,
            action: row.action_id,
            turn: row.turn_id,
            resource_namespace: row.resource_namespace,
            resource_name: row.resource_name,
            evidence: json(&row.evidence),
            status: row.status,
            resolved_at: row.resolved_at.map(jiff_sqlx::Timestamp::to_jiff),
        })
        .collect()
}

/// The single `access_restore` card on the fleet.
pub(crate) async fn only_card(lane: &Lane) -> Card {
    let mut all = cards(lane).await;
    assert_eq!(all.len(), 1, "expected exactly one card: {all:?}");
    all.remove(0)
}

/// Answer turn body and `resumes_turn_id`.
pub(crate) async fn answer_turn(lane: &Lane, turn: &Uuid7) -> (Value, Option<String>) {
    let body = lane
        .event_column(turn.as_str(), "request_json")
        .await
        .expect("answer turn body");
    let resumes = lane.event_column(turn.as_str(), "resumes_turn_id").await;
    (json(&body), resumes)
}

fn json(text: &str) -> Value {
    serde_json::from_str(text).expect("valid JSON")
}
