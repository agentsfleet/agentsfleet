//! Runner messages and access routes: authentication guard, strict validation,
//! `ProblemResponse` mapping with `current_state` on every 409, and live
//! proactive Slack channel lookup + idempotent replay before external lookup.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use af_core::error_code::{self, ErrorCode};
use afd_auth::runner::Liveness;
use afd_fleet::run::refusal::FleetRefusal;
use axum::Router;
use http::{Method, StatusCode};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use super::{RUN_ID, RUNNER_TOKEN, TENANT_KEY};
use crate::harness::{Fleet, code_of, json_body, runner_id, send};

const ITEM_ID: &str = "01924f4e-0000-7000-8000-00000000d111";

type RefusalCase = (
    fn() -> afd_fleet::Error,
    StatusCode,
    ErrorCode,
    Option<&'static str>,
);

const MESSAGE_REFUSAL_CASES: &[RefusalCase] = &[
    (
        || FleetRefusal::ChannelInvalid.into(),
        StatusCode::BAD_REQUEST,
        error_code::FLEET_CHANNEL_INVALID,
        None,
    ),
    (
        || FleetRefusal::ProviderNotConnected.into(),
        StatusCode::CONFLICT,
        error_code::FLEET_PROVIDER_NOT_CONNECTED,
        Some("provider_not_connected"),
    ),
    (
        || FleetRefusal::ChannelNotJoined.into(),
        StatusCode::CONFLICT,
        error_code::FLEET_CHANNEL_NOT_JOINED,
        Some("channel_not_joined"),
    ),
    (
        || FleetRefusal::SlackReconnectRequired.into(),
        StatusCode::CONFLICT,
        error_code::FLEET_SLACK_RECONNECT_REQUIRED,
        Some("slack_reconnect_required"),
    ),
    (
        || FleetRefusal::ChannelLookupUnavailable.into(),
        StatusCode::BAD_GATEWAY,
        error_code::APP_VENDOR_DEADLINE,
        None,
    ),
    (
        afd_fleet::Error::stale_fence,
        StatusCode::CONFLICT,
        error_code::RUN_STALE_FENCING_TOKEN,
        Some("superseded"),
    ),
];

const ACCESS_REFUSAL_CASES: &[RefusalCase] = &[
    (
        || FleetRefusal::ProviderNotConnected.into(),
        StatusCode::CONFLICT,
        error_code::FLEET_PROVIDER_NOT_CONNECTED,
        Some("provider_not_connected"),
    ),
    (
        afd_fleet::Error::stale_fence,
        StatusCode::CONFLICT,
        error_code::RUN_STALE_FENCING_TOKEN,
        Some("superseded"),
    ),
];

fn message_path() -> String {
    format!("/v1/runners/me/runs/{RUN_ID}/messages")
}

fn access_path() -> String {
    format!("/v1/runners/me/runs/{RUN_ID}/access")
}

fn valid_body() -> String {
    format!(
        r##"{{"fencing_token":7,"item_id":"{ITEM_ID}","call_number":1,"text":"Deploy done","channel":"#ops"}}"##
    )
}

fn router_with_refusal(refusal: fn() -> afd_fleet::Error) -> Router {
    Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .with_run_refusal(refusal)
        .router()
}

#[tokio::test]
async fn message_route_requires_runner_bearer_and_rejects_tenant_credentials() {
    let router = Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .router();

    for bearer in [None, Some(TENANT_KEY)] {
        let reply = send(
            &router,
            Method::POST,
            &message_path(),
            bearer,
            &valid_body(),
        )
        .await;
        assert_eq!(reply.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            code_of(reply).await,
            error_code::RUN_INVALID_RUNNER_TOKEN.as_str()
        );
    }
}

fn message_body_with_channel(channel: &str) -> String {
    format!(
        r#"{{"fencing_token":7,"item_id":"{ITEM_ID}","call_number":1,"text":"hi","channel":"{channel}"}}"#
    )
}

#[tokio::test]
async fn message_route_rejects_invalid_channel_with_dedicated_code() {
    let router = Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .router();
    let too_long = "a".repeat(82);
    for channel in ["", "   ", "#bad space", too_long.as_str()] {
        let body = message_body_with_channel(channel);
        let reply = send(
            &router,
            Method::POST,
            &message_path(),
            Some(RUNNER_TOKEN),
            &body,
        )
        .await;
        assert_eq!(
            reply.status(),
            StatusCode::BAD_REQUEST,
            "channel: {channel}"
        );
        assert_eq!(
            code_of(reply).await,
            error_code::FLEET_CHANNEL_INVALID.as_str()
        );
    }
}

#[tokio::test]
async fn message_route_rejects_empty_text_with_invalid_request() {
    let router = Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .router();
    let empty_text =
        format!(r#"{{"fencing_token":7,"item_id":"{ITEM_ID}","call_number":1,"text":""}}"#);
    let reply = send(
        &router,
        Method::POST,
        &message_path(),
        Some(RUNNER_TOKEN),
        &empty_text,
    )
    .await;
    assert_eq!(reply.status(), StatusCode::BAD_REQUEST);
    let problem = json_body(reply).await;
    assert_eq!(
        problem.get("error_code").and_then(Value::as_str),
        Some(error_code::INVALID_REQUEST.as_str())
    );
    assert!(
        problem
            .get("detail")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .contains("text must be nonempty")
    );
}

async fn assert_refusals(path: &str, body: &str, cases: &[RefusalCase]) {
    for &(refusal, expected_status, expected_code, expected_state) in cases {
        let router = router_with_refusal(refusal);
        let reply = send(&router, Method::POST, path, Some(RUNNER_TOKEN), body).await;
        assert_eq!(reply.status(), expected_status, "{expected_code:?}");
        let problem = json_body(reply).await;
        assert_eq!(
            problem.get("error_code").and_then(Value::as_str),
            Some(expected_code.as_str()),
            "{problem}"
        );
        assert_eq!(
            problem.get("current_state").and_then(Value::as_str),
            expected_state,
            "{problem}"
        );
    }
}

#[tokio::test]
async fn message_route_renders_every_channel_refusal_code_status_and_current_state() {
    assert_refusals(&message_path(), &valid_body(), MESSAGE_REFUSAL_CASES).await;
}

#[tokio::test]
async fn access_route_renders_conflict_current_state() {
    let body = r#"{"fencing_token":7,"name":"slack"}"#;
    assert_refusals(&access_path(), body, ACCESS_REFUSAL_CASES).await;
}

async fn spawn_fake_slack() -> Result<(String, Arc<AtomicUsize>, Arc<AtomicUsize>), std::io::Error>
{
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let lookups = Arc::new(AtomicUsize::new(0));
    let posts = Arc::new(AtomicUsize::new(0));
    let (l_cnt, p_cnt) = (Arc::clone(&lookups), Arc::clone(&posts));
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = [0_u8; 4096];
            let Ok(read) = stream.read(&mut buf).await else {
                continue;
            };
            let req = String::from_utf8_lossy(buf.get(..read).unwrap_or_default());
            let (status, body) = if req.contains("/users.conversations") {
                if l_cnt.fetch_add(1, Ordering::SeqCst) == 0 {
                    (
                        "200 OK",
                        r#"{"ok":true,"channels":[{"id":"C0123456789","name":"ops"}],"response_metadata":{"next_cursor":""}}"#,
                    )
                } else {
                    ("500 Internal Server Error", "boom")
                }
            } else if req.contains("/chat.postMessage") {
                p_cnt.fetch_add(1, Ordering::SeqCst);
                ("200 OK", r#"{"ok":true,"ts":"1700000000.000200"}"#)
            } else {
                ("200 OK", r#"{"ok":true,"messages":[]}"#)
            };
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            if stream.write_all(reply.as_bytes()).await.is_ok() {
                drop(stream.shutdown().await);
            }
        }
    });
    Ok((format!("http://{addr}"), lookups, posts))
}

async fn seal_slack_grant(
    database: &afd_db::Db,
    vault: &afd_vault::Vault,
    tenant: &af_core::id::Uuid7,
    now: jiff::Timestamp,
) -> Result<(), Box<dyn std::error::Error>> {
    use afd_app::Provider;
    use afd_db::test_util::mint_id;
    use afd_vault::{Kind, SecretBody};

    let mut conn = database.acquire().await?;
    sqlx::query(
        "INSERT INTO app.connections \
           (id, provider, external_account_id, tenant_id, metadata, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, now(), now())",
    )
    .bind(mint_id())
    .bind(Provider::Slack.id())
    .bind(format!("T-{tenant}"))
    .bind(tenant)
    .bind(json!({"bot_user_id": "U-LIVE-BOT"}))
    .execute(&mut *conn)
    .await?;
    drop(conn);

    let grant_raw = serde_json::value::RawValue::from_string(
        json!({"bot_token": "xoxb-live-test"}).to_string(),
    )?;
    let body = SecretBody::parse(&grant_raw, Kind::Connection)?;
    vault
        .tenant_upsert(tenant, Provider::Slack.grant_key(), &body, now)
        .await?;
    Ok(())
}

async fn assert_reply_message_cost(
    router: &Router,
    owner: &afd_db::Db,
    database: &afd_db::Db,
    fleet: &af_core::id::Uuid7,
    fence: u64,
    token: &str,
    path: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    use afd_db::test_util::mint_id;
    use afd_db::test_util::statements::Window;

    // Reply-thread POST: 1 auth + 7 handler SQL RTs excl. BEGIN/COMMIT (down from 1 + 10),
    // and 1 auth + 5 handler acquires (down from 1 + 6).
    sqlx::query(
        "UPDATE loops.active_turns \
            SET reply_provider = 'github', reply_address = 'acme/repo#1' \
          WHERE fleet_id = $1",
    )
    .bind(fleet)
    .execute(&mut *owner.acquire().await?)
    .await?;
    let reply_body = json!({
        "fencing_token": fence, "item_id": mint_id().as_str(), "call_number": 2, "text": "Update"
    })
    .to_string();
    let acq = database.acquires();
    let window = Window::open(owner).await;
    let reply = send(router, Method::POST, path, Some(token), &reply_body).await;
    let ran = window.close().await;
    assert_eq!(reply.status(), StatusCode::OK);
    let observed = (
        ran.calls_containing("run_expires_at"),
        ran.calls_containing("loops.items"),
        ran.calls_containing("pg_advisory_xact_lock"),
        ran.total(),
        database.acquires() - acq,
    );
    assert_eq!(observed, (1, 3, 1, 8, 6), "{:?}", ran.statements());
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_message_route_resolves_delivers_and_replays_without_relookup()
-> Result<(), Box<dyn std::error::Error>> {
    use af_core::clock;
    use afd_auth::scope::ScopeSet;
    use afd_db::config::DbRole;
    use afd_db::test_util::statements::{Window, counted_database};
    use afd_db::test_util::{OwnedRows, mint_id};

    let (slack_base, lookups, posts) = spawn_fake_slack().await?;
    let (lane, owner) = counted_database().await;
    let database = lane.open(DbRole::Api, &[]).await;
    let now = clock::now();
    let mut cleanup = OwnedRows::new(&lane);
    let seeded = super::test_integration_subagents::seed_run(&database, &mut cleanup, now).await;
    let base = Fleet::live(database.clone(), "runner_msg_live", ScopeSet::EMPTY)
        .at(now)
        .with_slack_api_base(&database, slack_base);
    let service = base.native_run_service(database.clone());
    seal_slack_grant(&database, &service.vault, &seeded.tenant, now).await?;
    let router = base.with_live_run_service(service).router();
    let path = format!("/v1/runners/me/runs/{}/messages", seeded.run_id);
    let proactive = json!({
        "fencing_token": seeded.fence, "item_id": mint_id().as_str(),
        "call_number": 1, "text": "Deploy live", "channel": "#ops"
    })
    .to_string();

    for attempt in 0..2 {
        let acq = database.acquires();
        let window = Window::open(&owner).await;
        let reply = send(
            &router,
            Method::POST,
            &path,
            Some(&seeded.token),
            &proactive,
        )
        .await;
        let ran = window.close().await;
        assert_eq!(reply.status(), StatusCode::OK);
        assert_eq!(json_body(reply).await, json!({"delivered": true}));
        assert_eq!(
            (lookups.load(Ordering::SeqCst), posts.load(Ordering::SeqCst)),
            (1, 1)
        );
        assert_eq!(
            ran.calls_containing("run_expires_at"),
            1,
            "{:?}",
            ran.statements()
        );
        if attempt == 0 {
            assert_eq!(
                ran.calls_containing("loops.items"),
                3,
                "{:?}",
                ran.statements()
            );
        } else {
            assert_eq!(
                (ran.total(), database.acquires() - acq),
                (3, 3),
                "{:?}",
                ran.statements()
            );
        }
    }

    assert_reply_message_cost(
        &router,
        &owner,
        &database,
        &seeded.fleet,
        seeded.fence,
        &seeded.token,
        &path,
    )
    .await?;
    cleanup.finish().await?;
    database.close().await;
    owner.close().await;
    lane.cleanup().await;
    Ok(())
}
