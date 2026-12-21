//! Integration proofs for every `Interjector::resolve_slack_channel` outcome
//! against real `Grants` and a loopback Slack `users.conversations` server.

use std::time::Duration;

use afd_connector::slack::ChannelTarget;
use afd_outbound::Interjector;
use afd_outbound::interim::ChannelResolveFailure;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use super::BOT_TOKEN;
use super::fixture::Fixture;

async fn serve_slack(status: &'static str, body: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = [0_u8; 4096];
            if stream.read(&mut buf).await.is_ok() {
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                if stream.write_all(response.as_bytes()).await.is_ok() {
                    drop(stream.shutdown().await);
                }
            }
        }
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn resolve_slack_channel_reports_not_connected_without_grant() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    let interjector = Interjector::new(fixture.poster("http://127.0.0.1:1"));
    let target = ChannelTarget::parse("#ops").expect("valid target");

    let res = interjector
        .resolve_slack_channel(fixture.workspace(), &target, Duration::from_secs(2))
        .await;
    assert_eq!(res, Err(ChannelResolveFailure::NotConnected));
    fixture.cleanup().await;
}

#[tokio::test]
async fn resolve_slack_channel_resolves_name_and_reports_not_in_channel() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    fixture.seal_grant(BOT_TOKEN).await;

    let ok_base = serve_slack(
        "200 OK",
        r#"{"ok":true,"channels":[{"id":"C0123456789","name":"ops"}],"response_metadata":{"next_cursor":""}}"#.to_owned(),
    )
    .await;
    let ops = ChannelTarget::parse("#ops").expect("valid");
    assert_eq!(
        Interjector::new(fixture.poster(&ok_base))
            .resolve_slack_channel(fixture.workspace(), &ops, Duration::from_secs(2))
            .await,
        Ok("C0123456789".to_owned())
    );

    let miss_base = serve_slack(
        "200 OK",
        r#"{"ok":true,"channels":[{"id":"C0123456789","name":"ops"}],"response_metadata":{"next_cursor":""}}"#.to_owned(),
    )
    .await;
    let other = ChannelTarget::parse("#secret-room").expect("valid");
    assert_eq!(
        Interjector::new(fixture.poster(&miss_base))
            .resolve_slack_channel(fixture.workspace(), &other, Duration::from_secs(2))
            .await,
        Err(ChannelResolveFailure::NotInChannel)
    );
    fixture.cleanup().await;
}

#[tokio::test]
async fn resolve_slack_channel_handles_missing_scope_and_unavailable() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    fixture.seal_grant(BOT_TOKEN).await;

    let scope_base_id = serve_slack(
        "200 OK",
        r#"{"ok":false,"error":"missing_scope"}"#.to_owned(),
    )
    .await;
    let id_target = ChannelTarget::parse("C0123456789").expect("valid id");
    assert_eq!(
        Interjector::new(fixture.poster(&scope_base_id))
            .resolve_slack_channel(fixture.workspace(), &id_target, Duration::from_secs(2))
            .await,
        Ok("C0123456789".to_owned())
    );

    let scope_base_name = serve_slack(
        "200 OK",
        r#"{"ok":false,"error":"missing_scope"}"#.to_owned(),
    )
    .await;
    let name_target = ChannelTarget::parse("#ops").expect("valid name");
    assert_eq!(
        Interjector::new(fixture.poster(&scope_base_name))
            .resolve_slack_channel(fixture.workspace(), &name_target, Duration::from_secs(2))
            .await,
        Err(ChannelResolveFailure::ReconnectRequired)
    );

    let err_base = serve_slack("500 Internal Server Error", "boom".to_owned()).await;
    assert_eq!(
        Interjector::new(fixture.poster(&err_base))
            .resolve_slack_channel(fixture.workspace(), &name_target, Duration::from_secs(2))
            .await,
        Err(ChannelResolveFailure::Unavailable)
    );
    fixture.cleanup().await;
}
