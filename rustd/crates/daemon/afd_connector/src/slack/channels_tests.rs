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
    for bad in [
        "",
        "   ",
        "#",
        "#has space",
        "bad/slash",
        "bad:colon",
        "no\0nul",
        &"a".repeat(81),
    ] {
        assert_eq!(
            ChannelTarget::parse(bad),
            Err(InvalidChannelTarget),
            "must reject `{bad}`"
        );
    }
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
