//! Exercise the actual browser session and input commands over a scripted peer.

#![expect(
    clippy::unwrap_used,
    reason = "a failed fixture step should fail the test"
)]

use af_core::clock::SystemClock;
use af_egress::fixture::policy;
use af_egress::testing::{CountingMint, FakeResolver};
use af_guest_wire::timing::CALL_DEADLINE;
use af_wire::policy::{ExecutionPolicy, HttpEgress};
use async_tungstenite::tokio::accept_async;
use async_tungstenite::tungstenite::Message;
use futures_util::StreamExt as _;
use guffbolt::tools::browser::{Action, Snapshot};
use guffbolt::tools::code;
use serde_json::{Map, Value, json};
use tokio::io::DuplexStream;
use tokio::task::JoinHandle;

use self::guest::BrowserGuest;
use super::{Egress, Peer, Session};

mod guest;
mod lifecycle;
mod network;
mod pages;
mod peer;
mod targets;

const FIRST: &str = "https://93.184.216.34/open";
const SECOND: &str = "https://93.184.216.34/next";
const TAB: &str = "page-session";
const FRAME: &str = "main-frame";

struct Fixture {
    policy: ExecutionPolicy<'static>,
    mint: CountingMint,
    resolver: FakeResolver,
    guest: BrowserGuest,
}

impl Fixture {
    fn new() -> Self {
        let mut policy = policy();
        policy.network_policy.http_egress = HttpEgress::Public;
        Self {
            policy,
            mint: CountingMint::never(),
            resolver: FakeResolver::default(),
            guest: BrowserGuest::default(),
        }
    }

    async fn start(
        &self,
        script: impl IntoIterator<Item = Step> + Send,
    ) -> (Session<'_>, JoinHandle<()>) {
        let steps: Vec<_> = startup().into_iter().chain(script).collect();
        let (session, server) = self.connect(steps).await;
        (session.unwrap(), server)
    }

    async fn connect(
        &self,
        script: impl IntoIterator<Item = Step> + Send,
    ) -> (
        Result<Session<'_>, guffbolt::tools::Refusal>,
        JoinHandle<()>,
    ) {
        let (client, server) = scripted_peer(script);
        let peer = Peer::connect(Box::new(client), "/devtools/browser/test".into())
            .await
            .unwrap();
        let guard = Egress::new("browser-test", &self.policy, &self.mint, &SystemClock);
        let session = Session::start(
            peer,
            guard,
            &self.resolver,
            &self.guest,
            crate::config::BROWSER_TIMEOUT,
            crate::config::BROWSER_SNAPSHOT_MAX_BYTES,
        )
        .await;
        (session, server)
    }
}

struct Step {
    method: &'static str,
    session: Option<&'static str>,
    params: Value,
    response: Option<Value>,
    before: Vec<Value>,
    events: Vec<Value>,
}

impl Step {
    fn reply(method: &'static str, result: Value) -> Self {
        Self {
            method,
            session: None,
            params: json!({}),
            response: Some(Value::Object(Map::from_iter([("result".into(), result)]))),
            before: Vec::new(),
            events: Vec::new(),
        }
    }

    fn disconnect(method: &'static str) -> Self {
        Self {
            response: None,
            ..Self::reply(method, json!({}))
        }
    }

    fn refuses(method: &'static str) -> Self {
        Self {
            response: Some(json!({"error": {"code": -32000, "message": "command refused"}})),
            ..Self::reply(method, json!({}))
        }
    }

    fn on_session(mut self, session: &'static str) -> Self {
        self.session = Some(session);
        self
    }

    fn with_params(mut self, params: Value) -> Self {
        self.params = params;
        self
    }

    fn before_reply(mut self, events: Vec<Value>) -> Self {
        self.before = events;
        self
    }

    fn with_events(mut self, events: Vec<Value>) -> Self {
        self.events = events;
        self
    }
}

fn scripted_peer(steps: impl IntoIterator<Item = Step>) -> (DuplexStream, JoinHandle<()>) {
    let (client, server) = tokio::io::duplex(16 * 1024);
    (
        client,
        tokio::spawn(serve(server, steps.into_iter().collect())),
    )
}

async fn serve(stream: DuplexStream, steps: Vec<Step>) {
    let serve = async {
        let mut socket = accept_async(stream).await.unwrap();
        for step in steps {
            let request = socket.next().await.unwrap().unwrap().into_text().unwrap();
            let command: Value = serde_json::from_str(request.as_str()).unwrap();
            assert_eq!(
                command.get("method").and_then(Value::as_str),
                Some(step.method)
            );
            if let Some(session) = step.session {
                assert_eq!(
                    command.get("sessionId").and_then(Value::as_str),
                    Some(session)
                );
            }
            let params = command.get("params").unwrap();
            for (name, value) in step.params.as_object().unwrap() {
                assert_eq!(params.get(name), Some(value), "{} {name}", step.method);
            }
            for event in step.before {
                socket.send(Message::text(event.to_string())).await.unwrap();
            }
            let Some(mut reply) = step.response else {
                return;
            };
            let id = command.get("id").unwrap().clone();
            reply.as_object_mut().unwrap().insert("id".into(), id);
            socket.send(Message::text(reply.to_string())).await.unwrap();
            for event in step.events {
                socket.send(Message::text(event.to_string())).await.unwrap();
            }
        }
        // When the script ends, the caller must close without sending input.
        assert!(socket.next().await.is_none_or(|message| message.is_err()));
    };
    // The peer must stay open long enough to observe a call's own deadline.
    tokio::time::timeout(CALL_DEADLINE * 2, serve)
        .await
        .unwrap();
}

fn startup() -> [Step; 8] {
    [
        Step::reply("Target.setAutoAttach", json!({})).with_events(vec![json!({
            "method": "Target.attachedToTarget",
            "params": {
                "sessionId": TAB,
                "targetInfo": {
                    "targetId": "tab", "type": "page", "title": "", "url": "about:blank",
                    "attached": true, "canAccessOpener": false
                },
                "waitingForDebugger": true
            }
        })]),
        Step::reply("Fetch.enable", json!({})),
        Step::reply("Target.setAutoAttach", json!({})),
        Step::reply("Runtime.runIfWaitingForDebugger", json!({})),
        Step::reply("Page.enable", json!({})),
        Step::reply("DOM.enable", json!({})),
        Step::reply("Network.setBypassServiceWorker", json!({})),
        frame_tree("about:blank"),
    ]
}

fn frame(url: &str) -> Value {
    json!({
        "id": FRAME, "loaderId": "loader", "url": url, "domainAndRegistry": "",
        "securityOrigin": "https://93.184.216.34", "mimeType": "text/html",
        "secureContextType": "Secure", "crossOriginIsolatedContextType": "NotIsolated",
        "gatedAPIFeatures": []
    })
}

fn frame_tree(url: &str) -> Step {
    Step::reply(
        "Page.getFrameTree",
        json!({"frameTree": {"frame": frame(url)}}),
    )
}

fn navigation(url: &str) -> Vec<Value> {
    vec![
        json!({"sessionId": TAB, "method": "Page.frameStartedLoading", "params": {"frameId": FRAME}}),
        json!({"sessionId": TAB, "method": "Page.frameNavigated", "params": {"frame": frame(url), "type": "Navigation"}}),
        json!({"sessionId": TAB, "method": "Page.frameStoppedLoading", "params": {"frameId": FRAME}}),
    ]
}

fn snapshot(url: &str, title: &str) -> [Step; 2] {
    [
        Step::reply(
            "Page.getNavigationHistory",
            json!({
                "currentIndex": 0,
                "entries": [{"id": 1, "url": url, "userTypedURL": url, "title": title, "transitionType": "link"}]
            }),
        ),
        Step::reply(
            "Accessibility.getFullAXTree",
            json!({"nodes": [
                {"nodeId": "7", "ignored": false, "backendDOMNodeId": 7,
                 "role": {"type": "role", "value": "link"}, "name": {"type": "computedString", "value": "Next"}},
                {"nodeId": "8", "ignored": false, "backendDOMNodeId": 8,
                 "role": {"type": "role", "value": "button"}, "name": {"type": "computedString", "value": "Confirm"}}
            ]}),
        ),
    ]
}

fn open_page(url: &str, title: &str) -> impl Iterator<Item = Step> {
    std::iter::once(
        Step::reply("Page.navigate", json!({"frameId": FRAME}))
            .with_params(json!({"url": url}))
            .with_events(navigation(url)),
    )
    // Navigation events can arrive after the navigate reply. The session
    // reads history again if the document changed during its first read.
    .chain(snapshot(url, title))
    .chain(snapshot(url, title))
}

fn reference(snapshot: &Snapshot, label: &str) -> String {
    snapshot
        .text
        .lines()
        .find_map(|line| {
            line.strip_prefix(label)?
                .strip_prefix(" [")?
                .strip_suffix(']')
        })
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn a_click_on_a_reference_answers_the_fresh_snapshot() {
    let fixture = Fixture::new();
    let click = [
        frame_tree(FIRST),
        Step::reply(
            "DOM.resolveNode",
            json!({"object": {"type": "object", "objectId": "link-object"}}),
        )
        .with_params(json!({"backendNodeId": 7})),
        Step::reply(
            "Runtime.callFunctionOn",
            json!({"result": {"type": "boolean", "value": true}}),
        )
        .with_params(json!({"objectId": "link-object"}))
        .with_events(navigation(SECOND)),
    ];
    let steps = open_page(FIRST, "First page")
        .chain(click)
        .chain(snapshot(SECOND, "Next page"))
        .chain([frame_tree(SECOND)]);
    let (mut session, server) = fixture.start(steps).await;

    let opened = session.open(&fixture.guest, FIRST).await.unwrap();
    assert_eq!(opened.source.url, FIRST);
    assert_eq!(opened.source.title.as_deref(), Some("First page"));
    let link = reference(&opened, "link Next");
    let button = reference(&opened, "button Confirm");
    assert_ne!(link, button);
    let clicked = session
        .act(&fixture.guest, Action::Click { target: link })
        .await
        .unwrap();
    assert_eq!(clicked.source.url, SECOND);
    assert_eq!(clicked.source.title.as_deref(), Some("Next page"));
    let refused = session
        .act(&fixture.guest, Action::Click { target: button })
        .await
        .unwrap_err();
    assert_eq!(refused.code, code::STALE_REF);
    drop(session);
    server.await.unwrap();
}

#[tokio::test]
async fn a_new_browser_refuses_a_reference_from_its_predecessor() {
    let fixture = Fixture::new();
    let (mut previous, old_peer) = fixture.start(open_page(FIRST, "First page")).await;
    let old = previous.open(&fixture.guest, FIRST).await.unwrap();
    let old_reference = reference(&old, "link Next");
    drop(previous);
    old_peer.await.unwrap();

    let script = open_page(FIRST, "First page").chain([frame_tree(FIRST)]);
    let (mut current, new_peer) = fixture.start(script).await;
    let fresh = current.open(&fixture.guest, FIRST).await.unwrap();
    assert_ne!(old_reference, reference(&fresh, "link Next"));
    let refused = current
        .act(
            &fixture.guest,
            Action::Click {
                target: old_reference,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code, code::STALE_REF);
    drop(current);
    new_peer.await.unwrap();
}

#[tokio::test]
async fn a_page_lost_mid_load_says_that_it_closed() {
    let fixture = Fixture::new();
    let (mut session, server) = fixture
        .start([Step::disconnect("Page.navigate").with_params(json!({"url": FIRST}))])
        .await;
    let refused = session.open(&fixture.guest, FIRST).await.unwrap_err();
    assert_eq!(refused.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(refused.detail, "The page closed.");
    server.await.unwrap();
}
