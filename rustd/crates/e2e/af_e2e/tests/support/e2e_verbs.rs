//! What the runner-verb suites stand up beside a booted daemon: a loopback
//! Slack, a Slack grant, and an event admitted from a Slack thread.
//!
//! Split from `e2e.rs` by concern (RULE FLL): that file boots and seeds the
//! scenario every suite shares, and this one adds the vendor and HTTP helpers
//! the runner verb suites reach.
#![allow(
    dead_code,
    reason = "test support: shared by several test binaries, each using a subset"
)]
#![expect(
    clippy::expect_used,
    reason = "test support: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_connector::Provider;
use afd_connector::test_util::FakeSlack;
use afd_turns::{IncomingTurn, Key, Producer, Reply, Turns};
use serde_json::{Value, json};

use crate::definition_install::seal_kind;
use crate::e2e::{ACTOR, REQUEST_JSON, Scenario};

/// The bot token a scenario's Slack grant carries.
pub(crate) const BOT_TOKEN: &str = "xoxb-fixture-interim-bot";
/// The bot user the same grant recorded.
pub(crate) const BOT_USER: &str = "U0FIXTUREINTERIM";
/// The channel an admitted Slack event came from.
pub(crate) const CHANNEL: &str = "C0FIXTUREINTERIM";
/// The thread inside it.
pub(crate) const THREAD: &str = "1712345678.000200";

/// Seals a Slack grant and its `connector.installs` row for the scenario's
/// workspace, under the daemon's key.
pub(crate) async fn seal_slack_grant(scene: &Scenario) {
    let now = af_core::clock::now();
    let body = json!({"bot_token": BOT_TOKEN});
    seal_kind(
        &scene.booted,
        &scene.workspace,
        Provider::Slack.grant_key(),
        afd_vault::Kind::Connection,
        &body.to_string(),
        now,
    )
    .await;
    let install_id = Entropy::new().uuid7(now).expect("install id");
    let mut connection = scene
        .booted
        .database
        .acquire()
        .await
        .expect("a database connection");
    let tenant_id: Uuid7 =
        sqlx::query_scalar("SELECT tenant_id FROM identity.workspaces WHERE id = $1")
            .bind(&scene.workspace)
            .fetch_one(&mut *connection)
            .await
            .expect("workspace tenant");
    sqlx::query(
        "INSERT INTO connector.installs \
         (id, provider, external_account_id, tenant_id, metadata, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, now(), now()) \
         ON CONFLICT (provider, external_account_id) \
         DO UPDATE SET tenant_id = EXCLUDED.tenant_id, metadata = EXCLUDED.metadata, updated_at = now()",
    )
    .bind(&install_id)
    .bind(Provider::Slack.id())
    .bind(format!("T0FIXTURE-{}", scene.workspace))
    .bind(&tenant_id)
    .bind(json!({"bot_user_id": BOT_USER}))
    .execute(&mut *connection)
    .await
    .expect("Slack install row inserts");
}

/// Admits an event on the scenario's fleet from a Slack thread, so an answer
/// or a line said before it is owed there.
pub(crate) async fn enqueue_from_thread(scene: &Scenario) -> Uuid7 {
    let address = json!({"team_id": "T0FIXTURE", "channel_id": CHANNEL, "thread_ts": THREAD});
    let address = address.to_string();
    let admitted = Turns::for_tests(scene.booted.database.clone(), scene.booted.bus.clone())
        .admit(IncomingTurn {
            producer: Producer::Steer,
            key: Key::Unrepeatable,
            fleet: &scene.fleet,
            workspace: &scene.workspace,
            actor: ACTOR,
            event_type: crate::e2e::EVENT_TYPE,
            request_json: REQUEST_JSON,
            reply: Reply::To {
                connector: Provider::Slack.id(),
                address: &address,
            },
            sender_id: None,
        })
        .await
        .expect("the ledger must admit the event");
    admitted.stored.id
}

/// The `chat.postMessage` bodies `slack` received, in order.
pub(crate) fn posts(slack: &FakeSlack) -> Vec<Value> {
    slack
        .requests()
        .into_iter()
        .filter(afd_connector::test_util::Request::is_post)
        .map(|request| request.body)
        .collect()
}

/// A request to `path` with `method`, carrying the runner's credential and,
/// when given, a JSON body.
pub(crate) async fn send(
    http: &reqwest::Client,
    scene: &Scenario,
    method: reqwest::Method,
    path: &str,
    body: Option<&Value>,
) -> reqwest::Response {
    let request = http
        .request(method, format!("{}{path}", scene.base))
        .bearer_auth(&scene.token);
    let request = match body {
        Some(body) => request
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(serde_json::to_vec(body).expect("the fixture body serializes")),
        None => request,
    };
    request.send().await.expect("the booted daemon answers")
}
