use std::time::Duration;

use af_crypto::secret::SecretString;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use super::{
    ChannelLookupError, ChannelTarget, InvalidChannelTarget, Unavailable, resolve_channel,
};

#[test]
fn channel_target_parses_ids_names_and_rejects_bad_shapes() {
    assert_eq!(
        ChannelTarget::parse("C0123456789"),
        Ok(ChannelTarget::Id("C0123456789".to_owned()))
    );
    assert_eq!(
        ChannelTarget::parse("G9ABC1234"),
        Ok(ChannelTarget::Id("G9ABC1234".to_owned()))
    );
    assert_eq!(
        ChannelTarget::parse("D12345678"),
        Ok(ChannelTarget::Id("D12345678".to_owned()))
    );
    assert_eq!(
        ChannelTarget::parse("#agentsfleet-acceptance"),
        Ok(ChannelTarget::Name("agentsfleet-acceptance".to_owned()))
    );
    assert_eq!(
        ChannelTarget::parse("  Ops_Alerts "),
        Ok(ChannelTarget::Name("ops_alerts".to_owned()))
    );
    // Uppercase bare channel names starting with C/G/D must stay names, not IDs.
    for bare_caps in ["DEV", "GENERAL", "DOCS", "CI", "CLOUD"] {
        assert_eq!(
            ChannelTarget::parse(bare_caps),
            Ok(ChannelTarget::Name(bare_caps.to_ascii_lowercase())),
            "bare uppercase name `{bare_caps}` must not be misclassified as a channel ID"
        );
    }
    let too_long_id = format!("C{}", "0".repeat(80));
    for bad in [
        "",
        "   ",
        "#",
        "#has space",
        "bad/slash",
        "bad:colon",
        "no\0nul",
        &"a".repeat(81),
        &too_long_id,
    ] {
        assert_eq!(
            ChannelTarget::parse(bad),
            Err(InvalidChannelTarget),
            "must reject `{bad}`"
        );
    }
    assert_eq!(
        InvalidChannelTarget.to_string(),
        "invalid Slack channel target"
    );
}

async fn serve_pages(
    pages: Vec<(&'static str, String)>,
) -> Result<String, Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    tokio::spawn(async move {
        for (status, body) in pages {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0_u8; 4096];
            if stream.read(&mut buf).await.is_err() {
                continue;
            }
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            if stream.write_all(response.as_bytes()).await.is_err() {
                continue;
            }
            drop(stream.shutdown().await);
        }
    });
    Ok(format!("http://{addr}"))
}

fn loopback_client() -> Result<reqwest::Client, Box<dyn std::error::Error>> {
    Ok(afd_identity::direct(Duration::from_secs(5)).build()?)
}

#[tokio::test]
async fn resolve_channel_walks_pages_and_returns_canonical_id()
-> Result<(), Box<dyn std::error::Error>> {
    let base = serve_pages(vec![
        (
            "200 OK",
            r#"{"ok":true,"channels":[{"id":"C111111111","name":"general"}],"response_metadata":{"next_cursor":"cur-2"}}"#.to_owned(),
        ),
        (
            "200 OK",
            r#"{"ok":true,"channels":[{"id":"G222222222","name":"agentsfleet-acceptance"}],"response_metadata":{"next_cursor":""}}"#.to_owned(),
        ),
    ])
    .await?;
    let client = loopback_client()?;
    let token = SecretString::new("xoxb-test".to_owned());
    let target = ChannelTarget::parse("#agentsfleet-acceptance")?;

    assert_eq!(
        resolve_channel(&client, &base, &token, &target, Duration::from_secs(2)).await,
        Ok("G222222222".to_owned())
    );
    Ok(())
}

#[tokio::test]
async fn resolve_channel_reports_not_in_channel_when_absent()
-> Result<(), Box<dyn std::error::Error>> {
    let base = serve_pages(vec![(
        "200 OK",
        r#"{"ok":true,"channels":[{"id":"C111111111","name":"other"}],"response_metadata":{"next_cursor":""}}"#.to_owned(),
    )])
    .await?;
    let token = SecretString::new("xoxb-test".to_owned());
    let target = ChannelTarget::parse("#missing")?;
    assert_eq!(
        resolve_channel(
            &loopback_client()?,
            &base,
            &token,
            &target,
            Duration::from_secs(2)
        )
        .await,
        Err(ChannelLookupError::NotInChannel)
    );
    Ok(())
}

#[tokio::test]
async fn resolve_channel_reports_missing_scope() -> Result<(), Box<dyn std::error::Error>> {
    let base = serve_pages(vec![(
        "200 OK",
        r#"{"ok":false,"error":"missing_scope"}"#.to_owned(),
    )])
    .await?;
    let token = SecretString::new("xoxb-test".to_owned());
    let target = ChannelTarget::parse("#missing")?;
    assert_eq!(
        resolve_channel(
            &loopback_client()?,
            &base,
            &token,
            &target,
            Duration::from_secs(2)
        )
        .await,
        Err(ChannelLookupError::MissingScope)
    );
    Ok(())
}

#[tokio::test]
async fn resolve_channel_reports_http_status_errors_as_unavailable()
-> Result<(), Box<dyn std::error::Error>> {
    let base = serve_pages(vec![("500 Internal Server Error", "oops".to_owned())]).await?;
    let token = SecretString::new("xoxb-test".to_owned());
    let target = ChannelTarget::parse("#missing")?;
    assert_eq!(
        resolve_channel(
            &loopback_client()?,
            &base,
            &token,
            &target,
            Duration::from_secs(2)
        )
        .await,
        Err(ChannelLookupError::Unavailable(Unavailable::Status))
    );
    Ok(())
}

#[tokio::test]
async fn resolve_channel_matches_id_and_uppercase_name_with_digits()
-> Result<(), Box<dyn std::error::Error>> {
    let body = r#"{"ok":true,"channels":[{"id":"","name":"ops"},{"id":"C111111111","name":"ops"},{"id":"C222222222","name":"cloud2025"}],"response_metadata":{"next_cursor":""}}"#;
    let base = serve_pages(vec![
        ("200 OK", body.to_owned()),
        ("200 OK", body.to_owned()),
    ])
    .await?;
    let client = loopback_client()?;
    let token = SecretString::new("xoxb-test".to_owned());

    let by_id = ChannelTarget::parse("C111111111")?;
    assert_eq!(
        resolve_channel(&client, &base, &token, &by_id, Duration::from_secs(2)).await,
        Ok("C111111111".to_owned())
    );
    let upper_name = ChannelTarget::parse("CLOUD2025")?;
    assert_eq!(
        resolve_channel(&client, &base, &token, &upper_name, Duration::from_secs(2)).await,
        Ok("C222222222".to_owned())
    );
    Ok(())
}

#[tokio::test]
async fn resolve_channel_stops_on_repeated_cursor_and_maps_body_faults()
-> Result<(), Box<dyn std::error::Error>> {
    let repeated = r#"{"ok":true,"channels":[],"response_metadata":{"next_cursor":"stuck"}}"#;
    let base = serve_pages(vec![
        ("200 OK", repeated.to_owned()),
        ("200 OK", repeated.to_owned()),
    ])
    .await?;
    let client = loopback_client()?;
    let token = SecretString::new("xoxb-test".to_owned());
    let target = ChannelTarget::parse("#ops")?;
    assert_eq!(
        resolve_channel(&client, &base, &token, &target, Duration::from_secs(2)).await,
        Err(ChannelLookupError::NotInChannel)
    );

    let bad_json = serve_pages(vec![("200 OK", "not-json".to_owned())]).await?;
    assert_eq!(
        resolve_channel(&client, &bad_json, &token, &target, Duration::from_secs(2)).await,
        Err(ChannelLookupError::Unavailable(Unavailable::Unreadable))
    );

    let refused = serve_pages(vec![(
        "200 OK",
        r#"{"ok":false,"error":"invalid_auth"}"#.to_owned(),
    )])
    .await?;
    assert_eq!(
        resolve_channel(&client, &refused, &token, &target, Duration::from_secs(2)).await,
        Err(ChannelLookupError::Unavailable(Unavailable::Refused))
    );
    Ok(())
}

#[tokio::test]
async fn resolve_channel_maps_unreachable_and_timeout_faults()
-> Result<(), Box<dyn std::error::Error>> {
    let client = loopback_client()?;
    let token = SecretString::new("xoxb-test".to_owned());
    let target = ChannelTarget::parse("#ops")?;

    let closed_listener = TcpListener::bind("127.0.0.1:0").await?;
    let closed_addr = closed_listener.local_addr()?;
    drop(closed_listener);
    assert_eq!(
        resolve_channel(
            &client,
            &format!("http://{closed_addr}"),
            &token,
            &target,
            Duration::from_secs(2),
        )
        .await,
        Err(ChannelLookupError::Unavailable(Unavailable::Unreachable))
    );

    let slow_listener = TcpListener::bind("127.0.0.1:0").await?;
    let slow_addr = slow_listener.local_addr()?;
    let accept_task = tokio::spawn(async move {
        if let Ok((_stream, _)) = slow_listener.accept().await {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
    assert_eq!(
        resolve_channel(
            &client,
            &format!("http://{slow_addr}"),
            &token,
            &target,
            Duration::from_millis(30),
        )
        .await,
        Err(ChannelLookupError::Unavailable(Unavailable::Timeout))
    );
    accept_task.abort();
    Ok(())
}
