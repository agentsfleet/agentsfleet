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
struct RecordedSend {
    token: String,
    user_key: String,
    message: String,
    title: Option<String>,
    priority: NotifyPriority,
}

#[derive(Debug)]
struct FakeNotifier {
    replies: Mutex<VecDeque<Result<(), NotifyFailure>>>,
    sent: Mutex<Vec<RecordedSend>>,
}

impl FakeNotifier {
    fn replying(replies: Vec<Result<(), NotifyFailure>>) -> Arc<Self> {
        Arc::new(Self {
            replies: Mutex::new(replies.into()),
            sent: Mutex::new(Vec::new()),
        })
    }

    fn sent(&self) -> Vec<RecordedSend> {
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

    fn validate_user<'a>(
        &'a self,
        _token: &'a SecretString,
        _user_key: &'a SecretString,
        _timeout: Duration,
    ) -> BoxFuture<'a, Result<bool, NotifyFailure>> {
        Box::pin(std::future::ready(Ok(true)))
    }
}

struct NotifyScenario {
    admin: Uuid7,
    live: Live,
    plane: RunService,
    notifier: Arc<FakeNotifier>,
    fence: u64,
}

impl NotifyScenario {
    async fn new(f: &Fixtures, replies: Vec<Result<(), NotifyFailure>>) -> Self {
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

    async fn seed_app(&self, f: &Fixtures) {
        f.store_secret_kind(
            &self.admin,
            "app-pushover",
            Kind::PlatformKey,
            &json!({"token": APP_TOKEN, "subscription_code": SUB_CODE}),
        )
        .await;
    }

    async fn seed_connection(&self, f: &Fixtures) {
        f.store_secret_kind(
            &self.live.workspace,
            "pushover",
            Kind::Connection,
            &json!({"integration": "pushover", "user_key": USER_KEY, "connected_at_ms": 1_700_000_000_000_i64}),
        )
        .await;
    }

    fn request<'a>(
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

    async fn standing(&self) -> afd_fleet::run::Standing {
        self.plane
            .standing(&self.live.ready.runner, self.live.run_id(), self.fence)
            .await
            .expect("live standing")
    }
}

#[tokio::test]
async fn integration_notify_sends_once_and_replays() {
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

#[tokio::test]
async fn integration_notify_refuses_an_unconnected_workspace() {
    let fixtures = Fixtures::create().await;
    let scenario = NotifyScenario::new(&fixtures, vec![Ok(())]).await;
    scenario.seed_app(&fixtures).await;
    let standing = scenario.standing().await;
    let item_id = mint_id();
    let req = scenario.request(item_id.as_str(), 1, "No connection");

    assert_eq!(
        scenario
            .plane
            .notify(&standing, &req)
            .await
            .expect_err("not connected")
            .code(),
        error_code::NOTIFY_NOT_CONNECTED
    );
    assert_eq!(scenario.notifier.sent().len(), 0);

    // A custom_secret named "pushover" is NOT a connection and must also be refused.
    fixtures
        .store_secret_kind(
            &scenario.live.workspace,
            "pushover",
            Kind::CustomSecret,
            &json!({"token": "wrong", "host": "api.pushover.net"}),
        )
        .await;
    assert_eq!(
        scenario
            .plane
            .notify(&standing, &req)
            .await
            .expect_err("wrong kind")
            .code(),
        error_code::NOTIFY_NOT_CONNECTED
    );
    assert_eq!(scenario.notifier.sent().len(), 0);
    fixtures.cleanup().await;
}

#[tokio::test]
async fn integration_notify_refuses_without_the_platform_app() {
    let fixtures = Fixtures::create().await;
    let scenario = NotifyScenario::new(&fixtures, vec![Ok(())]).await;
    scenario.seed_connection(&fixtures).await;
    let standing = scenario.standing().await;
    let item_id = mint_id();
    let req = scenario.request(item_id.as_str(), 1, "No app");

    assert_eq!(
        scenario
            .plane
            .notify(&standing, &req)
            .await
            .expect_err("unconfigured")
            .code(),
        error_code::NOTIFY_UNCONFIGURED
    );
    assert_eq!(scenario.notifier.sent().len(), 0);
    fixtures.cleanup().await;
}

#[tokio::test]
async fn integration_notify_vendor_refusal_preserves_connection_and_maps_deadline() {
    let fixtures = Fixtures::create().await;
    let scenario = NotifyScenario::new(
        &fixtures,
        vec![
            Err(NotifyFailure::VendorRefused {
                status: 400,
                detail: "user key invalid".to_owned(),
            }),
            Err(NotifyFailure::DeadlineExceeded),
        ],
    )
    .await;
    scenario.seed_app(&fixtures).await;
    scenario.seed_connection(&fixtures).await;
    let standing = scenario.standing().await;
    let item_id = mint_id();
    let req = scenario.request(item_id.as_str(), 1, "Alert");

    let refused = scenario
        .plane
        .notify(&standing, &req)
        .await
        .expect_err("vendor 4xx");
    assert_eq!(refused.code(), error_code::NOTIFY_VENDOR_REFUSED);
    assert!(
        refused
            .notify_failure()
            .expect("notify failure")
            .detail()
            .contains("HTTP 400")
    );
    // Connection is NOT auto-forgotten on 4xx send failure.
    let still_present = scenario
        .plane
        .vault
        .load(
            &scenario.live.workspace,
            &afd_vault::SecretName::parse("pushover").expect("name"),
        )
        .await
        .expect("vault read");
    assert!(
        still_present.is_some(),
        "4xx must not auto-forget connection"
    );

    assert_eq!(
        scenario
            .plane
            .notify(&standing, &req)
            .await
            .expect_err("deadline")
            .code(),
        error_code::NOTIFY_DEADLINE_EXCEEDED
    );
    fixtures.cleanup().await;
}

#[tokio::test]
async fn integration_notify_refuses_a_stale_fence() {
    let fixtures = Fixtures::create().await;
    let scenario = NotifyScenario::new(&fixtures, vec![Ok(())]).await;
    scenario.seed_app(&fixtures).await;
    scenario.seed_connection(&fixtures).await;

    let stale = scenario
        .plane
        .standing(
            &scenario.live.ready.runner,
            scenario.live.run_id(),
            scenario.fence + 1,
        )
        .await
        .expect_err("stale fence refused");
    assert_eq!(stale.code(), error_code::RUN_STALE_FENCING_TOKEN);
    assert_eq!(scenario.notifier.sent().len(), 0);
    fixtures.cleanup().await;
}
