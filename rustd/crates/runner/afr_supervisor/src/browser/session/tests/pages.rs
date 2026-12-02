//! Browser actions address the current DOM, and replies describe the resulting page.

#![expect(
    clippy::unwrap_used,
    reason = "a failed fixture step should fail the test"
)]

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use guffbolt::tools::browser::Direction;

use super::{
    Action, FIRST, FRAME, Fixture, SECOND, Step, TAB, Value, code, frame_tree, json, open_page,
    reference, snapshot,
};

#[tokio::test]
async fn typing_focuses_the_referenced_element_and_submits_only_when_requested() {
    for submit in [false, true] {
        let fixture = Fixture::new();
        let mut script = open_page(FIRST, "Form").collect::<Vec<_>>();
        script.extend([
            frame_tree(FIRST),
            Step::reply("DOM.focus", json!({}))
                .on_session(TAB)
                .with_params(json!({"backendNodeId": 8})),
            Step::reply("Input.insertText", json!({}))
                .on_session(TAB)
                .with_params(json!({"text": "A typed value"})),
        ]);
        if submit {
            for event in ["keyDown", "keyUp"] {
                script.push(Step::reply("Input.dispatchKeyEvent", json!({})).on_session(TAB)
                    .with_params(json!({"type": event, "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13})));
            }
        }
        script.extend(snapshot(FIRST, "Form updated"));
        let (mut session, server) = fixture.start(script).await;
        let opened = session.open(&fixture.guest, FIRST).await.unwrap();
        let target = reference(&opened, "button Confirm");
        let updated = session
            .act(
                &fixture.guest,
                Action::Type {
                    target: target.clone(),
                    text: "A typed value".into(),
                    submit,
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.source.title.as_deref(), Some("Form updated"));
        assert_ne!(reference(&updated, "button Confirm"), target);
        drop(session);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn a_document_replaced_during_focus_does_not_receive_the_old_element_input() {
    let fixture = Fixture::new();
    let changed = json!({"sessionId": TAB, "method": "DOM.documentUpdated", "params": {}});
    let steps = open_page(FIRST, "Form").chain([
        frame_tree(FIRST),
        Step::reply("DOM.focus", json!({}))
            .with_params(json!({"backendNodeId": 8}))
            .before_reply(vec![changed]),
    ]);
    let (mut session, server) = fixture.start(steps).await;
    let opened = session.open(&fixture.guest, FIRST).await.unwrap();
    let target = reference(&opened, "button Confirm");
    let refusal = session
        .act(
            &fixture.guest,
            Action::Type {
                target: target.clone(),
                text: "A typed value".into(),
                submit: true,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(refusal.code, code::STALE_REF);
    assert!(refusal.detail.contains(&target));
    drop(session);
    server.await.unwrap();
}

#[tokio::test]
async fn scroll_moves_one_viewport_in_the_requested_direction() {
    let fixture = Fixture::new();
    let movement = |expression| {
        Step::reply("Runtime.evaluate", json!({"result": {"type":"undefined"}}))
            .on_session(TAB)
            .with_params(json!({"expression": expression}))
    };
    let steps = open_page(FIRST, "Page")
        .chain([movement("window.scrollBy(0, window.innerHeight)")])
        .chain(snapshot(FIRST, "Scrolled down"))
        .chain([movement("window.scrollBy(0, -window.innerHeight)")])
        .chain(snapshot(FIRST, "Scrolled up"));
    let (mut session, server) = fixture.start(steps).await;
    session.open(&fixture.guest, FIRST).await.unwrap();
    for (direction, title) in [
        (Direction::Down, "Scrolled down"),
        (Direction::Up, "Scrolled up"),
    ] {
        let updated = session
            .act(&fixture.guest, Action::Scroll { direction })
            .await
            .unwrap();
        assert_eq!(updated.source.title.as_deref(), Some(title));
    }
    drop(session);
    server.await.unwrap();
}

#[tokio::test]
async fn a_screenshot_returns_the_image_bytes_and_refuses_unreadable_data() {
    let fixture = Fixture::new();
    let image = b"\x89PNG\r\n\x1a\n";
    let steps = open_page(FIRST, "Page").chain([
        Step::reply(
            "Page.captureScreenshot",
            json!({"data": STANDARD.encode(image)}),
        )
        .on_session(TAB),
        Step::reply("Page.captureScreenshot", json!({"data": "?"})).on_session(TAB),
    ]);
    let (mut session, server) = fixture.start(steps).await;
    session.open(&fixture.guest, FIRST).await.unwrap();
    assert_eq!(
        session.screenshot(&fixture.guest).await.unwrap().as_ref(),
        image
    );
    let refusal = session.screenshot(&fixture.guest).await.unwrap_err();
    assert_eq!(refusal.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(refusal.detail, "The browser did not return a screenshot.");
    drop(session);
    server.await.unwrap();
}

#[tokio::test]
async fn back_waits_for_the_selected_history_entry_and_refuses_at_the_start() {
    let fixture = Fixture::new();
    let history = Step::reply(
        "Page.getNavigationHistory",
        json!({
            "currentIndex": 1,
            "entries": [
                {"id": 1, "url": FIRST, "userTypedURL": FIRST, "title": "First page", "transitionType": "link"},
                {"id": 2, "url": SECOND, "userTypedURL": SECOND, "title": "Second page", "transitionType": "link"}
            ],
        }),
    );
    let navigated = json!({"sessionId": TAB, "method": "Page.navigatedWithinDocument", "params": {
        "frameId": FRAME, "url": FIRST, "navigationType": "historyApi"
    }});
    let steps = open_page(SECOND, "Second page")
        .chain([
            history,
            Step::reply("Page.navigateToHistoryEntry", json!({}))
                .with_params(json!({"entryId": 1}))
                .with_events(vec![navigated]),
        ])
        .chain(snapshot(FIRST, "First page"))
        .chain(snapshot(FIRST, "First page").into_iter().take(1));
    let (mut session, server) = fixture.start(steps).await;
    let opened = session.open(&fixture.guest, SECOND).await.unwrap();
    let backed = session.act(&fixture.guest, Action::Back).await.unwrap();
    assert_eq!(backed.source.url, FIRST);
    assert_ne!(
        reference(&opened, "link Next"),
        reference(&backed, "link Next")
    );
    let refused = session.act(&fixture.guest, Action::Back).await.unwrap_err();
    assert_eq!(refused.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(refused.detail, "The browser has no previous page.");
    drop(session);
    server.await.unwrap();
}

#[tokio::test]
async fn a_download_or_navigation_error_is_refused_instead_of_returning_a_snapshot() {
    for reply in [
        json!({"frameId": FRAME, "isDownload": true}),
        json!({"frameId": FRAME, "errorText": "ERR_FAILED"}),
    ] {
        let fixture = Fixture::new();
        let (mut session, server) = fixture.start([Step::reply("Page.navigate", reply)]).await;
        let refusal = session.open(&fixture.guest, FIRST).await.unwrap_err();
        assert_eq!(refusal.code, code::BROWSER_UNAVAILABLE);
        assert_eq!(refusal.detail, "The browser could not load the page.");
        drop(session);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn a_click_whose_element_disappeared_reports_a_stale_reference() {
    let fixture = Fixture::new();
    let steps = open_page(FIRST, "Page").chain([
        frame_tree(FIRST),
        Step::reply(
            "DOM.resolveNode",
            json!({"object": {"type": "object", "objectId": "link-object"}}),
        ),
        Step::reply(
            "Runtime.callFunctionOn",
            json!({"result": {"type": "object", "subtype": "null", "value": Value::Null}}),
        )
        .with_params(json!({"objectId": "link-object"})),
    ]);
    let (mut session, server) = fixture.start(steps).await;
    let opened = session.open(&fixture.guest, FIRST).await.unwrap();
    let target = reference(&opened, "link Next");
    let refusal = session
        .act(
            &fixture.guest,
            Action::Click {
                target: target.clone(),
            },
        )
        .await
        .unwrap_err();
    assert_eq!(refusal.code, code::STALE_REF);
    assert!(refusal.detail.contains(&target));
    drop(session);
    server.await.unwrap();
}

#[tokio::test]
async fn a_document_replaced_while_resolving_an_element_cannot_receive_its_click() {
    let fixture = Fixture::new();
    let changed = json!({"sessionId": TAB, "method":"DOM.documentUpdated", "params":{}});
    let steps = open_page(FIRST, "Page").chain([
        frame_tree(FIRST),
        Step::reply(
            "DOM.resolveNode",
            json!({"object":{"type":"object","objectId":"link"}}),
        )
        .before_reply(vec![changed]),
    ]);
    let (mut session, server) = fixture.start(steps).await;
    let opened = session.open(&fixture.guest, FIRST).await.unwrap();
    let target = reference(&opened, "link Next");
    let refusal = session
        .act(
            &fixture.guest,
            Action::Click {
                target: target.clone(),
            },
        )
        .await
        .unwrap_err();
    assert_eq!(refusal.code, code::STALE_REF);
    assert!(refusal.detail.contains(&target));
    drop(session);
    server.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_click_reads_the_current_page_or_waits_for_the_navigation_it_started() {
    for navigates in [false, true] {
        let fixture = Fixture::new();
        let mut steps = open_page(FIRST, "Page").collect::<Vec<_>>();
        steps.extend([
            frame_tree(FIRST),
            Step::reply(
                "DOM.resolveNode",
                json!({"object":{"type":"object","objectId":"link"}}),
            ),
            Step::reply(
                "Runtime.callFunctionOn",
                json!({"result":{"type":"boolean","value":navigates}}),
            ),
        ]);
        if !navigates {
            steps.extend(snapshot(FIRST, "Updated page"));
        }
        let (mut session, server) = fixture.start(steps).await;
        let opened = session.open(&fixture.guest, FIRST).await.unwrap();
        let result = session
            .act(
                &fixture.guest,
                Action::Click {
                    target: reference(&opened, "link Next"),
                },
            )
            .await;
        if navigates {
            let refused = result.unwrap_err();
            assert_eq!(refused.code, code::TIMED_OUT);
            assert_eq!(refused.detail, "The page did not finish opening.");
        } else {
            let updated = result.unwrap();
            assert_eq!(updated.source.url, FIRST);
            assert_eq!(updated.source.title.as_deref(), Some("Updated page"));
        }
        drop(session);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn read_filters_labels_and_withholds_titles_with_embedded_urls() {
    let fixture = Fixture::new();
    let title = "Preview https://example.org/?private=fixture";
    let script = snapshot(FIRST, title);
    let (mut session, server) = fixture.start(script).await;
    let result = session
        .act(
            &fixture.guest,
            Action::Read {
                find: Some("nExT".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(result.source.url, FIRST);
    assert_eq!(result.source.title, None);
    assert!(result.text.starts_with("[redacted title]\n"));
    assert!(!result.text.contains(title));
    assert!(!result.text.contains("Confirm"));
    assert!(reference(&result, "link Next").ends_with("/e1"));
    drop(session);
    server.await.unwrap();
}

#[tokio::test]
async fn read_keeps_labeled_text_and_actionable_nodes_within_the_snapshot_limit() {
    let fixture = Fixture::new();
    let [history, _] = snapshot(FIRST, "Page");
    let nodes = json!({"nodes": [
        {"nodeId":"1", "ignored":false},
        {"nodeId":"2", "ignored":false, "name":{"type":"computedString","value":"A plain  label"}},
        {"nodeId":"3", "ignored":false, "backendDOMNodeId":3,
            "role":{"type":"role","value":"generic"}, "name":{"type":"computedString","value":"Focusable"},
            "properties":[{"name":"focusable","value":{"type":"booleanOrUndefined","value":true}}]},
        {"nodeId":"4", "ignored":true, "name":{"type":"computedString","value":"Hidden node"}},
        {"nodeId":"5", "ignored":false, "name":{"type":"computedString","value":"x".repeat(40_000)}},
        {"nodeId":"6", "ignored":false, "name":{"type":"computedString","value":"Too late"}}
    ]});
    let (mut session, server) = fixture
        .start([history, Step::reply("Accessibility.getFullAXTree", nodes)])
        .await;
    let snapshot = session
        .act(&fixture.guest, Action::Read { find: None })
        .await
        .unwrap();
    assert!(snapshot.text.contains("node A plain label\n"));
    assert!(reference(&snapshot, "generic Focusable").ends_with("/e1"));
    assert!(
        snapshot
            .text
            .ends_with("[Snapshot shortened. Read with find to narrow it.]\n")
    );
    assert!(!snapshot.text.contains("Hidden node"));
    assert!(!snapshot.text.contains("Too late"));
    drop(session);
    server.await.unwrap();
}

#[tokio::test]
async fn an_empty_history_has_no_browser_page_to_read() {
    let fixture = Fixture::new();
    let steps = [
        Step::reply(
            "Page.getNavigationHistory",
            json!({"currentIndex": -1, "entries": []}),
        ),
        Step::reply("Accessibility.getFullAXTree", json!({"nodes": []})),
    ];
    let (mut session, server) = fixture.start(steps).await;
    let refusal = session
        .act(&fixture.guest, Action::Read { find: None })
        .await
        .unwrap_err();
    assert_eq!(refusal.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(refusal.detail, "There is no open browser page.");
    drop(session);
    server.await.unwrap();
}
