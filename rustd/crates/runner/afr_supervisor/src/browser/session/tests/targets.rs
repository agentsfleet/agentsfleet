//! A target stays paused until its request interception is confirmed.

#![expect(
    clippy::unwrap_used,
    reason = "a failed fixture step should fail the test"
)]

use af_core::test_util::trace::Capture;

use super::{FIRST, FRAME, Fixture, Step, TAB, Value, code, frame, json, snapshot, startup};

const WORKER: &str = "worker-session";

fn attached(session: &str, id: &str, kind: &str, url: &str) -> Value {
    json!({
        "method": "Target.attachedToTarget",
        "params": {
            "sessionId": session,
            "targetInfo": {"targetId": id, "type": kind, "title": "", "url": url,
                "attached": true, "canAccessOpener": false},
            "waitingForDebugger": true
        }
    })
}

#[tokio::test]
async fn extra_tabs_close_and_child_targets_wait_for_request_interception() {
    let fixture = Fixture::new();
    let events = vec![
        attached("popup-session", "popup", "page", "about:blank"),
        attached(WORKER, "worker", "worker", FIRST),
        json!({"sessionId": WORKER, "method": "Page.frameStartedLoading", "params": {}}),
    ];
    let script = [
        Step::reply("Page.navigate", json!({"frameId": FRAME})).before_reply(events),
        Step::reply("Target.closeTarget", json!({"success": true}))
            .with_params(json!({"targetId": "popup"})),
        Step::reply("Fetch.enable", json!({})).on_session(WORKER),
        Step::reply("Target.setAutoAttach", json!({}))
            .on_session(WORKER)
            .with_params(
                json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true}),
            ),
        Step::reply("Runtime.runIfWaitingForDebugger", json!({}))
            .on_session(WORKER)
            .with_events(vec![
                json!({"method":"Target.detachedFromTarget", "params":{"sessionId": WORKER}}),
            ]),
    ]
    .into_iter()
    .chain(snapshot(FIRST, "Original tab"));
    let (mut session, server) = fixture.start(script).await;
    let opened = session.open(&fixture.guest, FIRST).await.unwrap();
    assert_eq!(opened.source.title.as_deref(), Some("Original tab"));
    assert_eq!(session.page.as_deref(), Some(TAB));
    drop(session);
    server.await.unwrap();
}

#[tokio::test]
async fn an_unexpected_initial_tab_never_starts_a_session() {
    let fixture = Fixture::new();
    let (session, server) = fixture
        .connect([Step::reply("Target.setAutoAttach", json!({}))
            .with_events(vec![attached(TAB, "tab", "page", FIRST)])])
        .await;
    let refusal = session.unwrap_err();
    assert_eq!(refusal.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(
        refusal.detail,
        "The browser started with an unexpected page."
    );
    server.await.unwrap();
}

#[tokio::test]
async fn a_refused_interception_command_never_releases_its_target() {
    let capture = Capture::install();
    let fixture = Fixture::new();
    let (session, server) = fixture
        .connect(
            startup()
                .into_iter()
                .take(1)
                .chain([Step::refuses("Fetch.enable").on_session(TAB)]),
        )
        .await;
    let refusal = session.unwrap_err();
    assert_eq!(refusal.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(
        refusal.detail,
        "The browser could not apply the request rules."
    );
    assert!(
        capture
            .events()
            .iter()
            .any(|event| event.field("code") == Some("-32000"))
    );
    server.await.unwrap();
}

#[tokio::test]
async fn losing_the_main_tab_during_navigation_reports_a_closed_page() {
    let fixture = Fixture::new();
    let detached = json!({"method": "Target.detachedFromTarget", "params": {"sessionId": TAB}});
    let (mut session, server) = fixture
        .start([
            Step::reply("Page.navigate", json!({"frameId": FRAME})).before_reply(vec![detached])
        ])
        .await;
    let refusal = session.open(&fixture.guest, FIRST).await.unwrap_err();
    assert_eq!(refusal.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(refusal.detail, "The page closed.");
    drop(session);
    server.await.unwrap();
}

#[tokio::test]
async fn child_frame_events_do_not_replace_the_main_document() {
    let fixture = Fixture::new();
    let mut child = frame(FIRST);
    let fields = child.as_object_mut().unwrap();
    fields.insert("id".into(), json!("child"));
    fields.insert("parentId".into(), json!(FRAME));
    let events = vec![
        json!({"sessionId": TAB, "method":"Page.frameStartedLoading", "params":{"frameId":"child"}}),
        json!({"sessionId": TAB, "method":"Page.frameNavigated", "params":{"frame": child, "type":"Navigation"}}),
        json!({"sessionId": TAB, "method":"Page.navigatedWithinDocument", "params":{"frameId":"child","url":FIRST,"navigationType":"fragment"}}),
        json!({"sessionId": TAB, "method":"Page.frameStoppedLoading", "params":{"frameId":"child"}}),
        json!({"sessionId": TAB, "method":"Page.loadEventFired", "params":{"timestamp":0}}),
    ];
    let script = std::iter::once(
        Step::reply("Page.navigate", json!({"frameId": FRAME})).before_reply(events),
    )
    .chain(snapshot(FIRST, "Main page"));
    let (mut session, server) = fixture.start(script).await;
    let opened = session.open(&fixture.guest, FIRST).await.unwrap();
    assert_eq!(opened.source.title.as_deref(), Some("Main page"));
    assert_eq!(
        session.frame.as_ref().map(AsRef::<str>::as_ref),
        Some(FRAME)
    );
    assert_eq!(session.document, 0);
    assert!(!session.loading);
    drop(session);
    server.await.unwrap();
}

#[tokio::test]
async fn malformed_page_events_cannot_be_used_as_navigation_evidence() {
    for method in [
        "Page.frameStartedLoading",
        "Page.frameStoppedLoading",
        "Page.frameNavigated",
        "Page.navigatedWithinDocument",
        "Target.detachedFromTarget",
    ] {
        let fixture = Fixture::new();
        let event = json!({"sessionId": TAB, "method": method, "params": {}});
        let (mut session, server) = fixture
            .start([
                Step::reply("Page.navigate", json!({"frameId": FRAME})).before_reply(vec![event])
            ])
            .await;
        let refusal = session.open(&fixture.guest, FIRST).await.unwrap_err();
        assert_eq!(refusal.code, code::BROWSER_UNAVAILABLE, "{method}");
        assert_eq!(
            refusal.detail, "The browser gave an unreadable reply.",
            "{method}"
        );
        drop(session);
        server.await.unwrap();
    }
}
