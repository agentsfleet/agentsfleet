//! Best-effort Slack ephemeral hint for mentions in unconfigured channels
//! (`M269_002` §3).
//!
//! Uses `chat.postEphemeral` so the hint is visible only to the person who
//! mentioned the bot without writing any `loops.done_connector_turns` row or binding
//! a notice carrier.

use std::time::Duration;

use af_crypto::secret::SecretString;
use serde_json::json;

use crate::connect::Connectors;
use crate::endpoint;
use crate::slack::SLACK_API_BASE;

const METHOD_POST_EPHEMERAL: &str = "/chat.postEphemeral";

/// Sends a best-effort Slack ephemeral hint naming active workspace fleets.
pub async fn post_ephemeral(
    client: &reqwest::Client,
    pinned: Option<&str>,
    token: &SecretString,
    channel: &str,
    user: &str,
    text: &str,
    deadline: Duration,
) {
    let raw = format!("{SLACK_API_BASE}{METHOD_POST_EPHEMERAL}");
    let Some(target) = endpoint::redirected(&raw, pinned) else {
        return;
    };
    let Ok(body) = serde_json::to_vec(&json!({
        "channel": channel,
        "user": user,
        "text": text,
    })) else {
        return;
    };
    let _ignored = client
        .post(target)
        .bearer_auth(token.expose())
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/json; charset=utf-8",
        )
        .timeout(deadline)
        .body(body)
        .send()
        .await;
}

impl Connectors {
    /// Sends a best-effort Slack ephemeral hint without holding any database
    /// connection (`M269_002` §3).
    pub async fn post_slack_ephemeral(
        &self,
        token: &SecretString,
        channel: &str,
        user: &str,
        text: &str,
    ) {
        post_ephemeral(
            &self.client,
            self.exchange.pinned_endpoint(),
            token,
            channel,
            user,
            text,
            self.timing.slack_read,
        )
        .await;
    }
}
