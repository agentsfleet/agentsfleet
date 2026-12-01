//! The guest's `DevTools` link is a WebSocket with typed command replies.

#![expect(
    clippy::unwrap_used,
    reason = "a failed fixture step should fail the test"
)]

use af_core::test_util::trace::Capture;
use async_tungstenite::tokio::accept_async;
use async_tungstenite::tungstenite::Message;
use chromiumoxide_cdp::cdp::browser_protocol::page;

use super::{FIRST, Fixture, Peer, Step, code, json};

const RESOURCE: &str = "/devtools/browser/test";

#[tokio::test]
async fn only_the_announced_devtools_resource_can_be_opened() {
    let capture = Capture::install();
    let (client, server) = tokio::io::duplex(1024);
    let refusal = Peer::connect(Box::new(client), "/unrelated".into())
        .await
        .unwrap_err();
    assert_eq!(refusal.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(
        refusal.detail,
        "The browser announced an invalid DevTools address."
    );
    drop(server);

    let (client, server) = tokio::io::duplex(1024);
    drop(server);
    let refusal = Peer::connect(Box::new(client), RESOURCE.into())
        .await
        .unwrap_err();
    assert_eq!(refusal.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(refusal.detail, "The page closed.");
    assert!(
        capture
            .events()
            .iter()
            .any(|event| event.field("error").is_some())
    );
}

#[tokio::test]
async fn a_disconnected_peer_refuses_commands_without_exposing_the_guest_address() {
    let capture = Capture::install();
    let (client, server) = tokio::io::duplex(1024);
    let remote = tokio::spawn(async move { drop(accept_async(server).await.unwrap()) });
    let mut peer = Peer::connect(Box::new(client), RESOURCE.into())
        .await
        .unwrap();
    remote.await.unwrap();
    assert_eq!(format!("{peer:?}"), "Peer { .. }");
    let refusal = peer
        .send(None, page::EnableParams::default())
        .await
        .unwrap_err();
    assert_eq!(refusal.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(refusal.detail, "The page closed.");
    assert!(
        capture
            .events()
            .iter()
            .any(|event| event.field("error").is_some())
    );
}

#[tokio::test]
async fn a_websocket_close_and_an_unreadable_reply_have_distinct_failures() {
    let capture = Capture::install();
    for (frame, detail) in [
        (Message::Close(None), "The page closed."),
        (
            Message::text("not a DevTools response"),
            "The browser gave an unreadable reply.",
        ),
    ] {
        let (client, server) = tokio::io::duplex(1024);
        let remote = tokio::spawn(async move {
            let mut socket = accept_async(server).await.unwrap();
            socket.send(Message::binary(vec![1])).await.unwrap();
            socket.send(frame).await.unwrap();
        });
        let mut peer = Peer::connect(Box::new(client), RESOURCE.into())
            .await
            .unwrap();
        let refusal = peer.next().await.unwrap_err();
        assert_eq!(refusal.code, code::BROWSER_UNAVAILABLE);
        assert_eq!(refusal.detail, detail);
        remote.await.unwrap();
    }
    assert!(
        capture
            .events()
            .iter()
            .any(|event| event.field("error_class").is_some())
    );
}

#[tokio::test]
async fn command_errors_and_replies_of_the_wrong_type_are_not_successes() {
    let capture = Capture::install();
    for (step, detail) in [
        (
            Step::refuses("Page.navigate"),
            "The browser could not complete the action.",
        ),
        (
            Step::reply("Page.navigate", json!({"frameId": false})),
            "The browser gave an unreadable reply.",
        ),
    ] {
        let fixture = Fixture::new();
        let (mut session, server) = fixture.start([step]).await;
        let refusal = session.open(&fixture.guest, FIRST).await.unwrap_err();
        assert_eq!(refusal.code, code::BROWSER_UNAVAILABLE);
        assert_eq!(refusal.detail, detail);
        drop(session);
        server.await.unwrap();
    }
    assert!(
        capture
            .events()
            .iter()
            .any(|event| event.field("code") == Some("-32000"))
    );
}
