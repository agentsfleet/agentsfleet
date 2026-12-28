//! Daemon-side `notify` integration tests: send once + replay via `run::effect`,
//! restricted egress compatibility, missing connection / non-connection row
//! refusals, unconfigured `app-pushover`, 429 allowance exhaustion, 4xx refusal
//! without auto-forget, timeout/5xx refusal, and stale fence refusal.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_core::error_code;
use af_core::id::Uuid7;
use af_core::test_util::trace::Capture;
use af_crypto::secret::SecretString;
use af_providers::notify::{NotifyFailure, OutboundNotification, Vendor};
use af_wire::notify::{NotifyPriority, NotifyRequest};
use afd_db::test_util::{WorkspaceSeed, mint_id};
use afd_fleet::run::RunService;
use afd_fleet::run::effect::{Claim, Effect, Landing};
use afd_vault::Kind;
use futures_util::future::BoxFuture;
use serde_json::json;

use super::access::Live;
use crate::support::Fixtures;

const APP_TOKEN: &str = "po-platform-fixture-token";
const SUB_CODE: &str = "sub-code-99";
const USER_KEY: &str = "uNotifyFixtureKey9876543210";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RecordedSend {
    pub(super) token: String,
    pub(super) user_key: String,
    pub(super) message: String,
    pub(super) title: Option<String>,
    pub(super) priority: NotifyPriority,
}

#[derive(Debug)]
pub(super) struct FakeNotifier {
    replies: Mutex<VecDeque<Result<(), NotifyFailure>>>,
    sent: Mutex<Vec<RecordedSend>>,
}

impl FakeNotifier {
    pub(super) fn replying(replies: Vec<Result<(), NotifyFailure>>) -> Arc<Self> {
        Arc::new(Self {
            replies: Mutex::new(replies.into()),
            sent: Mutex::new(Vec::new()),
        })
    }

    pub(super) fn sent(&self) -> Vec<RecordedSend> {
        self.sent.lock().expect("sent lock").clone()
    }
}

impl Vendor for FakeNotifier {
    fn send<'a>(
        &'a self,
        token: &'a SecretString,
        user_key: &'a SecretString,
        notification: OutboundNotification<'a>,
        _timeout: Duration,
    ) -> BoxFuture<'a, Result<(), NotifyFailure>> {
        self.sent.lock().expect("sent lock").push(RecordedSend {
            token: token.expose().to_owned(),
            user_key: user_key.expose().to_owned(),
            message: notification.message.to_owned(),
            title: notification.title.map(str::to_owned),
            priority: notification.priority,
        });
        let outcome = self
            .replies
            .lock()
            .expect("replies lock")
            .pop_front()
            .unwrap_or(Ok(()));
        Box::pin(std::future::ready(outcome))
    }
}

pub(super) struct NotifyScenario {
    pub(super) admin: Uuid7,
    pub(super) live: Live,
    pub(super) plane: RunService,
    pub(super) notifier: Arc<FakeNotifier>,
    pub(super) fence: u64,
}

impl NotifyScenario {
    pub(super) async fn new(f: &Fixtures, replies: Vec<Result<(), NotifyFailure>>) -> Self {
        let live = Live::issue(f).await;
        let admin = mint_id();
        let mut conn = f.database.acquire().await.expect("pooled conn");
        WorkspaceSeed::new(&admin, &live.ready.tenant)
            .insert(&mut *conn)
            .await
            .expect("admin workspace");
        drop(conn);
        let notifier = FakeNotifier::replying(replies);
        let mut plane = f.plane();
        plane.runs = plane
            .runs
            .with_web_workspace(Some(admin.clone()))
            .with_notifier(Arc::clone(&notifier) as Arc<dyn Vendor>);
        let fence = live
            .payload
            .get("fencing_token")
            .and_then(serde_json::Value::as_u64)
            .expect("fence");
        // Keep fleet on Restricted egress to prove notify does not depend on http_egress.
        f.set_network(&live.ready.fleet, "restricted", false).await;
        Self {
            admin,
            live,
            plane,
            notifier,
            fence,
        }
    }

    pub(super) async fn seed_app(&self, f: &Fixtures) {
        f.store_secret_kind(
            &self.admin,
            "app-pushover",
            Kind::PlatformKey,
            &json!({"token": APP_TOKEN, "subscription_code": SUB_CODE}),
        )
        .await;
    }

    pub(super) async fn seed_connection(&self, f: &Fixtures) {
        f.store_secret_kind(
            &self.live.workspace,
            "pushover",
            Kind::Connection,
            &json!({"app": "pushover", "user_key": USER_KEY, "connected_at_ms": 1_700_000_000_000_i64}),
        )
        .await;
    }

    pub(super) fn request<'a>(
        &self,
        item_id: &'a str,
        call_number: u64,
        message: &'a str,
    ) -> NotifyRequest<'a> {
        NotifyRequest {
            fencing_token: self.fence,
            item_id: Cow::Borrowed(item_id),
            call_number,
            message: Cow::Borrowed(message),
            title: Some(Cow::Borrowed("Deploy")),
            priority: NotifyPriority::High,
        }
    }

    pub(super) async fn standing(&self) -> afd_fleet::run::Standing {
        self.plane
            .standing(&self.live.ready.runner, self.live.run_id(), self.fence)
            .await
            .expect("live standing")
    }
}

#[tokio::test]
async fn test_integration_notify_sends_once_and_replays() {
    let fixtures = Fixtures::create().await;
    let scenario = NotifyScenario::new(
        &fixtures,
        vec![Ok(()), Err(NotifyFailure::AllowanceExhausted)],
    )
    .await;
    scenario.seed_app(&fixtures).await;
    scenario.seed_connection(&fixtures).await;

    let standing = scenario.standing().await;
    let item_id = mint_id();
    let req = scenario.request(item_id.as_str(), 1, "Release completed");
    let body = serde_json::to_vec(&req).expect("serialize");
    let call = afd_fleet::run::effect::asked(&body, &[]);
    let effect = Effect {
        item_id: &item_id,
        call_number: 1,
        fencing_token: scenario.fence,
        tool: "notify",
        call: &call,
        landing: Landing::OncePerTurn,
    };

    let capture = Capture::install();
    let claim = scenario
        .plane
        .claim_effect(&standing, effect)
        .await
        .expect("claim");
    let Claim::Fresh(claimed) = claim else {
        unreachable!("expected fresh claim");
    };
    let delivered = scenario
        .plane
        .notify(&standing, &req)
        .await
        .expect("delivered");
    assert!(delivered.response.delivered);
    let stored = serde_json::to_string(&delivered.response).expect("json");
    claimed
        .record(&json!({"priority": "high"}), &stored)
        .await
        .expect("record");

    let replay = scenario
        .plane
        .claim_effect(&standing, effect)
        .await
        .expect("replay");
    assert!(matches!(replay, Claim::Done(ref json) if json == &stored));
    let sent = scenario.notifier.sent();
    assert_eq!(sent.len(), 1);
    let first = sent.first().expect("recorded send");
    assert_eq!(first.token, APP_TOKEN);
    assert_eq!(first.user_key, USER_KEY);
    assert_eq!(first.priority, NotifyPriority::High);

    let item_2 = mint_id();
    let req_2 = scenario.request(item_2.as_str(), 2, "Second alert");
    let quota_err = scenario
        .plane
        .notify(&standing, &req_2)
        .await
        .expect_err("429 refused");
    assert_eq!(quota_err.code(), error_code::NOTIFY_ALLOWANCE_EXHAUSTED);

    let events = capture.events();
    let sent_event = events
        .iter()
        .find(|ev| ev.field("event") == Some("notify_sent"))
        .expect("notify_sent");
    assert_eq!(sent_event.field("priority"), Some("high"));
    assert!(sent_event.field("message").is_none());
    assert!(
        events
            .iter()
            .any(|ev| ev.field("event") == Some("notify_quota_exhausted"))
    );
    fixtures.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restricted_pushover_refuses_notify_and_omits_delivery_readiness() {
    let fixtures = Fixtures::create().await;
    let ready = super::ready_with_request(&fixtures, super::REQUEST_JSON).await;
    let _default = super::seed::seed_provider_resolution(&fixtures, &ready.fleet).await;
    let workspace = super::seed::workspace_of(&fixtures, &ready.fleet).await;
    fixtures
        .store_secret_kind(
            &workspace,
            "pushover",
            Kind::Connection,
            &json!({"app": "pushover", "user_key": USER_KEY, "connected_at_ms": 1_700_000_000_000_i64}),
        )
        .await;
    fixtures.restrict_vault(&ready.fleet, "pushover").await;

    let payload = super::access::delivered(&fixtures, &ready).await;
    let tools = payload
        .pointer("/policy/tools")
        .and_then(serde_json::Value::as_array)
        .expect("policy tools array");
    assert!(
        !tools.iter().any(|tool| tool.as_str() == Some("notify")),
        "restricted pushover must not offer notify tool: {tools:?}"
    );

    let run_id = Uuid7::parse(
        payload
            .get("run_id")
            .and_then(serde_json::Value::as_str)
            .expect("run id"),
    )
    .expect("uuid");
    let fence = payload
        .get("fencing_token")
        .and_then(serde_json::Value::as_u64)
        .expect("fence");
    let notifier = FakeNotifier::replying(vec![Ok(())]);
    let mut plane = fixtures.plane();
    plane.runs = plane
        .runs
        .with_notifier(Arc::clone(&notifier) as Arc<dyn Vendor>);
    let standing = plane
        .standing(&ready.runner, run_id, fence)
        .await
        .expect("live standing");
    let item = mint_id();
    let req = NotifyRequest {
        fencing_token: fence,
        item_id: Cow::Borrowed(item.as_str()),
        call_number: 1,
        message: Cow::Borrowed("Blocked alert"),
        title: Some(Cow::Borrowed("Deploy")),
        priority: NotifyPriority::High,
    };
    let err = plane
        .notify(&standing, &req)
        .await
        .expect_err("restricted pushover must refuse notify");
    assert_eq!(err.code(), error_code::ACCESS_RESTRICTED);
    assert_eq!(notifier.sent().len(), 0);
    fixtures.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_integration_notify_skips_installed_query_and_refuses_archived_fleet() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(afd_db::config::DbRole::Migrator).await;
    afd_db::test_util::statements::install(&owner).await;
    let scenario = NotifyScenario::new(&fixtures, vec![Ok(()), Ok(())]).await;
    scenario.seed_app(&fixtures).await;
    scenario.seed_connection(&fixtures).await;

    let standing = scenario.standing().await;
    let item_id = mint_id();
    let req = scenario.request(item_id.as_str(), 1, "Deploy complete");

    let acq_before = fixtures.database.acquires();
    let window = afd_db::test_util::statements::Window::open(&owner).await;
    let delivered = scenario
        .plane
        .notify(&standing, &req)
        .await
        .expect("notify delivers");
    let ran = window.close().await;
    assert!(delivered.response.delivered);
    // Drops installed_for from scrubber_for: 5 -> 4 SQL statements, 5 -> 4 acquires.
    assert_eq!(
        fixtures.database.acquires() - acq_before,
        4,
        "{:?}",
        ran.statements()
    );
    assert_eq!(ran.total(), 4, "{:?}", ran.statements());
    assert_eq!(
        ran.calls_containing("http_egress"),
        0,
        "{:?}",
        ran.statements()
    );

    // Archiving the fleet causes standing to carry archived status and notify to refuse
    // inside scrubber_for without dispatching to the vendor.
    sqlx::query("UPDATE fleet.fleets SET status = 'archived' WHERE id = $1")
        .bind(&scenario.live.ready.fleet)
        .execute(&mut *fixtures.database.acquire().await.expect("db"))
        .await
        .expect("archive fleet");
    let archived = scenario.standing().await;
    assert!(!archived.fleet_is_active());
    let err = scenario
        .plane
        .notify(&archived, &req)
        .await
        .expect_err("archived fleet notify refuses");
    assert_eq!(err.code(), error_code::RUN_NOT_FOUND);
    assert_eq!(scenario.notifier.sent().len(), 1);

    owner.close().await;
    fixtures.cleanup().await;
}
