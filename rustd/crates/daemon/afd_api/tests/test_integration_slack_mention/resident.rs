//! Unconfigured mentions create no fleet; notices reuse an existing stable carrier.
#![cfg(feature = "test-util")]

use super::notice::owed;
use super::resident_bound::{bind, bound};
use super::*;

async fn stored(fixture: &Fixture) -> Value {
    let mut connection = fixture.database().acquire().await.expect("observer");
    sqlx::query_scalar("SELECT jsonb_build_object('fleets', COALESCE((SELECT jsonb_agg(to_jsonb(f) ORDER BY f.id) FROM fleet.fleets f WHERE workspace_id=$1),'[]'::jsonb), 'triggers', COALESCE((SELECT jsonb_agg(to_jsonb(t) ORDER BY t.id) FROM fleet.triggers t WHERE t.workspace_id=$1),'[]'::jsonb))")
        .bind(fixture.workspace()).fetch_one(&mut *connection).await.expect("fleet snapshot")
}

#[tokio::test(flavor = "multi_thread")]
async fn unconfigured_mentions_do_not_create_fleets_or_turns_or_notices() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    let restricted = fixture
        .fleet_unpinned("release-review", FleetStatus::Active.as_str())
        .await;
    fixture.restrict_slack(&restricted).await;
    let before = stored(&fixture).await;
    let body = mention(
        &fixture.team,
        "EvUnconfigured",
        PERSON,
        &format!("<@{BOT_USER}> help deploy"),
    );
    for _ in 0..2 {
        let response = json_body(deliver(&fixture.router(), &body).await).await;
        assert_eq!(
            response.get("ignored").and_then(Value::as_str),
            Some("channel_not_configured")
        );
    }
    assert_eq!(fixture.turns().await, 0);
    assert!(owed(&fixture).await.is_empty());
    assert_eq!(stored(&fixture).await, before);
    let channel = CHANNEL.parse().expect("channel");
    assert!(
        fixture
            .ingress()
            .notice_owner(fixture.workspace(), PROVIDER.id(), &fixture.team, &channel)
            .await
            .expect("owner lookup")
            .is_none()
    );
    fixture.cleanup().await;
}

/// Perplexity-style Slack fallback: a mention in an unconfigured channel
/// reaches the workspace's active fleet without requiring a channel trigger.
#[tokio::test(flavor = "multi_thread")]
async fn unconfigured_channel_falls_back_to_workspace_active_fleets() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    let sole = fixture
        .fleet_unpinned("helper", FleetStatus::Active.as_str())
        .await;
    let router = fixture.router();

    let first = mention(
        &fixture.team,
        "EvFallback01",
        PERSON,
        &format!("<@{BOT_USER}> check deploy health"),
    );
    assert_eq!(deliver(&router, &first).await.status(), StatusCode::OK);
    let admitted = fixture
        .turn(&key(&fixture.team, "EvFallback01"))
        .await
        .expect("sole workspace fleet takes mention in unpinned channel");
    assert_eq!(admitted.fleet, sole);

    let second = fixture
        .fleet_unpinned("triage", FleetStatus::Active.as_str())
        .await;
    let named = mention(
        &fixture.team,
        "EvFallback02",
        PERSON,
        &format!("<@{BOT_USER}> triage: check error spike"),
    );
    assert_eq!(deliver(&router, &named).await.status(), StatusCode::OK);
    let admitted = fixture
        .turn(&key(&fixture.team, "EvFallback02"))
        .await
        .expect("named workspace fleet takes mention in unpinned channel");
    assert_eq!(admitted.fleet, second);

    let ambiguous = mention(
        &fixture.team,
        "EvFallback03",
        PERSON,
        &format!("<@{BOT_USER}> anyone there?"),
    );
    assert_eq!(deliver(&router, &ambiguous).await.status(), StatusCode::OK);
    assert!(
        fixture
            .turn(&key(&fixture.team, "EvFallback03"))
            .await
            .is_none()
    );
    let notices = owed(&fixture).await;
    assert_eq!(notices.len(), 1);
    assert!(notices[0].answer.contains("helper") && notices[0].answer.contains("triage"));
    fixture.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_notices_choose_one_existing_owner_without_changing_fleets() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    let first = fixture
        .fleet(
            &document("responder", CHANNEL),
            FleetStatus::Active.as_str(),
        )
        .await;
    let second = fixture
        .fleet(&document("triage", CHANNEL), FleetStatus::Active.as_str())
        .await;
    assert!(
        first.as_str() < second.as_str(),
        "fixture order is explicit"
    );
    let before = stored(&fixture).await;
    let one = mention(
        &fixture.team,
        "EvConcurrent01",
        PERSON,
        &format!("<@{BOT_USER}> help"),
    );
    let two = mention_in(
        &fixture.team,
        "EvConcurrent02",
        PERSON,
        &format!("<@{BOT_USER}> help"),
        "1700000000.000300",
    );
    let router = fixture.router();
    let (one, two) = tokio::join!(deliver(&router, &one), deliver(&router, &two));
    assert_eq!(
        (one.status(), two.status()),
        (StatusCode::OK, StatusCode::OK)
    );
    concurrent_outcome(&fixture, first.as_str(), before).await;
    fixture.cleanup().await;
}

async fn concurrent_outcome(fixture: &Fixture, first: &str, before: Value) {
    let notices = owed(fixture).await;
    assert_eq!(notices.len(), 2, "one notice per mention: {notices:?}");
    assert!(notices.iter().all(|notice| notice.owner == "responder"));
    assert_eq!(bound(fixture).await.0, first);
    assert_eq!(fixture.turns().await, 0);
    assert_eq!(stored(fixture).await, before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bound_carrier_remains_owner_when_subscribers_change() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    fixture
        .fleet(
            &document("responder", CHANNEL),
            FleetStatus::Active.as_str(),
        )
        .await;
    let carrier = fixture
        .fleet(
            &document("notice-carrier", "C0987654321"),
            FleetStatus::Active.as_str(),
        )
        .await;
    bind(&fixture, &carrier).await;
    fixture
        .fleet(&document("triage", CHANNEL), FleetStatus::Active.as_str())
        .await;
    let before = stored(&fixture).await;
    let body = mention(
        &fixture.team,
        "EvStable01",
        PERSON,
        &format!("<@{BOT_USER}> help"),
    );
    assert_eq!(
        deliver(&fixture.router(), &body).await.status(),
        StatusCode::OK
    );
    let notices = owed(&fixture).await;
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].owner, "notice-carrier");
    assert_eq!(bound(&fixture).await.0, carrier.as_str());
    assert_eq!(fixture.turns().await, 0);
    assert_eq!(stored(&fixture).await, before);
    fixture.cleanup().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_carrier_allows_the_next_notice_to_bind_a_current_subscriber() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    let carrier = fixture
        .fleet(
            &document("notice-carrier", "C0987654321"),
            FleetStatus::Active.as_str(),
        )
        .await;
    bind(&fixture, &carrier).await;
    let mut connection = fixture
        .database()
        .acquire()
        .await
        .expect("deletion fixture");
    sqlx::query("DELETE FROM fleet.fleets WHERE id=$1")
        .bind(carrier)
        .execute(&mut *connection)
        .await
        .expect("carrier deleted");
    drop(connection);
    let first = fixture
        .fleet(
            &document("responder", CHANNEL),
            FleetStatus::Active.as_str(),
        )
        .await;
    fixture
        .fleet(&document("triage", CHANNEL), FleetStatus::Active.as_str())
        .await;
    let body = mention(
        &fixture.team,
        "EvRebind01",
        PERSON,
        &format!("<@{BOT_USER}> help"),
    );
    assert_eq!(
        deliver(&fixture.router(), &body).await.status(),
        StatusCode::OK
    );
    assert_eq!(bound(&fixture).await.0, first.as_str());
    let notices = owed(&fixture).await;
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].owner, "responder");
    assert_eq!(fixture.turns().await, 0);
    fixture.cleanup().await;
}
