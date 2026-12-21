use af_core::error_code;
use afd_outbound::interim::ChannelResolveFailure;
use axum::response::IntoResponse as _;
use http::StatusCode;
use serde_json::Value;

use super::{
    STATE_CHANNEL_NOT_JOINED, STATE_PROVIDER_NOT_CONNECTED, STATE_SLACK_RECONNECT_REQUIRED,
    channel_refused,
};

async fn refusal_body(
    failure: ChannelResolveFailure,
) -> Result<(StatusCode, Value), Box<dyn std::error::Error>> {
    let response = channel_refused(failure).into_response();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024).await?;
    let body: Value = serde_json::from_slice(&bytes)?;
    Ok((status, body))
}

#[tokio::test]
async fn channel_refused_maps_every_resolve_failure_to_code_status_and_state()
-> Result<(), Box<dyn std::error::Error>> {
    let cases = [
        (
            ChannelResolveFailure::NotConnected,
            StatusCode::CONFLICT,
            error_code::FLEET_PROVIDER_NOT_CONNECTED.as_str(),
            Some(STATE_PROVIDER_NOT_CONNECTED),
        ),
        (
            ChannelResolveFailure::NotInChannel,
            StatusCode::CONFLICT,
            error_code::FLEET_CHANNEL_NOT_JOINED.as_str(),
            Some(STATE_CHANNEL_NOT_JOINED),
        ),
        (
            ChannelResolveFailure::ReconnectRequired,
            StatusCode::CONFLICT,
            error_code::FLEET_SLACK_RECONNECT_REQUIRED.as_str(),
            Some(STATE_SLACK_RECONNECT_REQUIRED),
        ),
        (
            ChannelResolveFailure::Unavailable,
            StatusCode::BAD_GATEWAY,
            error_code::CONNECTOR_VENDOR_DEADLINE.as_str(),
            None,
        ),
    ];

    for (failure, expected_status, expected_code, expected_state) in cases {
        let (status, body) = refusal_body(failure).await?;
        assert_eq!(status, expected_status, "{failure:?}");
        assert_eq!(
            body.get("error_code").and_then(Value::as_str),
            Some(expected_code),
            "{failure:?}: {body}"
        );
        assert_eq!(
            body.get("current_state").and_then(Value::as_str),
            expected_state,
            "{failure:?}: {body}"
        );
    }
    Ok(())
}
