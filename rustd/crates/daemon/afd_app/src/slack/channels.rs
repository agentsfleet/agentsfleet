//! Resolving a Slack channel name or identifier against the bot's own joined
//! conversations (`users.conversations`).
//!
//! Only channels the Slack app has been invited to appear in
//! `users.conversations`. Resolving `#name` here guarantees the bot never posts
//! uninvited, uses canonical channel IDs that survive renames, and works for
//! both public and private channels. No database connection is held across the
//! HTTP call.

use std::collections::HashSet;
use std::fmt;
use std::time::Duration;

use af_crypto::secret::SecretString;
use serde::Deserialize;

use super::Unavailable;

const METHOD_USERS_CONVERSATIONS: &str = "/users.conversations";
/// Slack's documented maximum channel name length (`conversations.create`: 80 Unicode characters).
// limit: CN09
const SLACK_CHANNEL_NAME_MAX_CHARS: usize = 80;
/// Slack recommends up to 200 items per page.
const PAGE_LIMIT: &str = "200";
const CONVERSATION_TYPES: &str = "public_channel,private_channel,im";

/// Why a caller-supplied Slack channel target failed syntax validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidChannelTarget;

impl fmt::Display for InvalidChannelTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid Slack channel target")
    }
}

impl std::error::Error for InvalidChannelTarget {}

/// A validated Slack channel target supplied by a caller: either a canonical
/// Slack channel ID (`C…`, `G…`, `D…`) or a channel name (`#ops` / `ops`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelTarget {
    /// Canonical Slack channel ID (`C…`, `G…`, or `D…`).
    Id(String),
    /// Normalized lowercase Slack channel name without a leading `#`.
    Name(String),
}

impl ChannelTarget {
    /// Parses a Slack channel ID or `#name` / `name` target.
    ///
    /// # Errors
    /// Returns [`InvalidChannelTarget`] when `raw` is empty, exceeds Slack's
    /// channel name length limit, or contains disallowed characters.
    pub fn parse(raw: &str) -> Result<Self, InvalidChannelTarget> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(InvalidChannelTarget);
        }
        if let Some(rest) = trimmed.strip_prefix(['C', 'G', 'D'])
            && rest.len() >= 8
            && trimmed.len() <= SLACK_CHANNEL_NAME_MAX_CHARS
            && rest.bytes().any(|byte| byte.is_ascii_digit())
            && rest
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
        {
            return Ok(Self::Id(trimmed.to_owned()));
        }
        let name = trimmed.strip_prefix('#').unwrap_or(trimmed);
        if name.is_empty()
            || name.chars().count() > SLACK_CHANNEL_NAME_MAX_CHARS
            || !name
                .chars()
                .all(|ch| ch.is_alphanumeric() || ch == '-' || ch == '_')
        {
            return Err(InvalidChannelTarget);
        }
        Ok(Self::Name(name.to_lowercase()))
    }
}

/// Why a Slack channel could not be resolved to a joined channel ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelLookupError {
    /// The Slack app is not a member of any conversation matching the target.
    NotInChannel,
    /// The workspace Slack token lacks `channels:read` / `groups:read` and must
    /// be reconnected before channel names can be looked up.
    MissingScope,
    /// Slack could not be reached, timed out, or refused for another reason.
    Unavailable(Unavailable),
}

#[derive(Debug, Default, Deserialize)]
struct ChannelsPage {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    channels: Vec<ChannelEntry>,
    #[serde(default)]
    response_metadata: PageMeta,
}

#[derive(Debug, Default, Deserialize)]
struct ChannelEntry {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
}

#[derive(Debug, Default, Deserialize)]
struct PageMeta {
    #[serde(default)]
    next_cursor: String,
}

/// Resolves `target` against the bot's own joined Slack conversations under one
/// whole-walk `deadline`, returning the canonical Slack channel ID.
///
/// # Errors
/// Returns [`ChannelLookupError::NotInChannel`] if the bot is not in a matching
/// channel, [`ChannelLookupError::MissingScope`] if the token lacks
/// `channels:read`/`groups:read`, or [`ChannelLookupError::Unavailable`] on
/// transport, timeout, or other Slack refusals.
pub async fn resolve_channel(
    client: &reqwest::Client,
    api_base: &str,
    token: &SecretString,
    target: &ChannelTarget,
    deadline: Duration,
) -> Result<String, ChannelLookupError> {
    let endpoint = format!("{api_base}{METHOD_USERS_CONVERSATIONS}");
    tokio::time::timeout(
        deadline,
        walk_channels(client, &endpoint, token.expose(), target),
    )
    .await
    .unwrap_or(Err(ChannelLookupError::Unavailable(Unavailable::Timeout)))
}

async fn fetch_channels_page(
    client: &reqwest::Client,
    endpoint: &str,
    token: &str,
    cursor: &str,
) -> Result<ChannelsPage, ChannelLookupError> {
    let mut form = vec![
        ("types", CONVERSATION_TYPES),
        ("exclude_archived", "true"),
        ("limit", PAGE_LIMIT),
    ];
    if !cursor.is_empty() {
        form.push(("cursor", cursor));
    }
    let response = client
        .post(endpoint)
        .bearer_auth(token)
        .form(&form)
        .send()
        .await
        .map_err(|_transport| ChannelLookupError::Unavailable(Unavailable::Unreachable))?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(ChannelLookupError::Unavailable(Unavailable::Status));
    }
    let body = response
        .text()
        .await
        .map_err(|_read| ChannelLookupError::Unavailable(Unavailable::Unreachable))?;
    let page: ChannelsPage = serde_json::from_str(&body)
        .map_err(|_shape| ChannelLookupError::Unavailable(Unavailable::Unreadable))?;
    if !page.ok {
        return match page.error.as_deref() {
            Some("missing_scope") => Err(ChannelLookupError::MissingScope),
            _ => Err(ChannelLookupError::Unavailable(Unavailable::Refused)),
        };
    }
    Ok(page)
}

async fn walk_channels(
    client: &reqwest::Client,
    endpoint: &str,
    token: &str,
    target: &ChannelTarget,
) -> Result<String, ChannelLookupError> {
    let mut cursor = String::new();
    let mut seen_cursors = HashSet::new();
    loop {
        let page = fetch_channels_page(client, endpoint, token, &cursor).await?;
        if let Some(found) = page
            .channels
            .into_iter()
            .find(|entry| matches_target(entry, target))
        {
            return Ok(found.id);
        }
        let next = page.response_metadata.next_cursor;
        if next.is_empty() || !seen_cursors.insert(next.clone()) {
            return Err(ChannelLookupError::NotInChannel);
        }
        cursor = next;
    }
}

fn matches_target(entry: &ChannelEntry, target: &ChannelTarget) -> bool {
    if entry.id.is_empty() {
        return false;
    }
    match target {
        ChannelTarget::Id(id) => entry.id == *id || entry.name.eq_ignore_ascii_case(id),
        ChannelTarget::Name(name) => entry.name.eq_ignore_ascii_case(name),
    }
}

#[cfg(test)]
#[path = "channels_tests.rs"]
mod tests;
