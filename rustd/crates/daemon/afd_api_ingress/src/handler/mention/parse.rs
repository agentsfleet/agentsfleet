//! Pure Slack Events API envelope parsing for mentions (`C...`/`G...`) and
//! direct messages (`message.im` on `D...`) (`M269_002` §3).

use af_fleet_runtime::config::ChannelId;
use afd_connector::slack::Thread;
use serde::Deserialize;

use super::{REASON_BOT_MESSAGE, REASON_UNREADABLE};
use crate::handler::webhook::REASON_UNSUPPORTED_EVENT;

/// The opening of a user mention in Slack's message markup: `<@U0123>`.
const MENTION_OPEN: &str = "<@";
/// Its close.
const MENTION_CLOSE: char = '>';

/// The delivery, as Slack's Events API wraps it.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Envelope {
    /// A subscribed event, with the team and Slack's own id for the delivery.
    EventCallback {
        team_id: String,
        event_id: String,
        event: Event,
    },
    /// Any other envelope; the handshake is answered before parsing reaches
    /// here.
    #[serde(other)]
    Other,
}

/// The event inside an `event_callback`.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Event {
    /// The bot was mentioned in a public (`C...`) or private (`G...`) channel.
    AppMention(Box<AppMention>),
    /// A message posted in a direct-message conversation (`channel_type == "im"`).
    Message(Box<DirectMessage>),
    /// An event this route does not act on.
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
struct AppMention {
    user: Option<String>,
    #[serde(default)]
    text: String,
    ts: String,
    thread_ts: Option<String>,
    channel: String,
    subtype: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DirectMessage {
    user: Option<String>,
    #[serde(default)]
    text: String,
    ts: String,
    thread_ts: Option<String>,
    channel: String,
    channel_type: Option<String>,
    subtype: Option<String>,
}

/// A mention or direct message a person made, past every drop that needs no datastore.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Asked {
    pub(crate) team_id: String,
    pub(crate) event_id: String,
    pub(crate) user: String,
    pub(crate) text: String,
    pub(crate) channel: ChannelId,
    /// The message's own timestamp, left out of thread history because it IS the question.
    pub(crate) ts: String,
    /// The thread's root: the message's own thread, or itself when starting one.
    pub(crate) thread_ts: String,
}

impl Asked {
    /// The thread the mention or DM was asked in, which is where it is answered.
    pub(crate) fn thread(&self) -> Thread {
        Thread {
            team_id: Some(self.team_id.clone()),
            channel_id: self.channel.as_str().to_owned(),
            thread_ts: self.thread_ts.clone(),
        }
    }
}

/// What a verified envelope is, before any datastore is asked.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Parsed {
    /// A person's mention in a channel or direct message to the bot.
    Asked(Asked),
    /// Acknowledged and dropped, with the reason.
    Dropped(&'static str),
}

/// Parses and filters one verified Slack envelope (`app_mention` or `message.im`).
pub(crate) fn parse(envelope: serde_json::Value) -> Parsed {
    let Ok(envelope) = serde_json::from_value::<Envelope>(envelope) else {
        return Parsed::Dropped(REASON_UNREADABLE);
    };
    let Envelope::EventCallback {
        team_id,
        event_id,
        event,
    } = envelope
    else {
        return Parsed::Dropped(REASON_UNSUPPORTED_EVENT);
    };
    match event {
        Event::AppMention(mention) => parse_app_mention(team_id, event_id, *mention),
        Event::Message(msg) => parse_direct_message(team_id, event_id, *msg),
        Event::Other => Parsed::Dropped(REASON_UNSUPPORTED_EVENT),
    }
}

fn parse_app_mention(team_id: String, event_id: String, mention: AppMention) -> Parsed {
    if mention.subtype.is_some() {
        return Parsed::Dropped(REASON_BOT_MESSAGE);
    }
    let Some(user) = mention.user.filter(|user| !user.is_empty()) else {
        return Parsed::Dropped(REASON_UNREADABLE);
    };
    if team_id.is_empty() || event_id.is_empty() || mention.ts.is_empty() {
        return Parsed::Dropped(REASON_UNREADABLE);
    }
    let Ok(channel) = mention
        .channel
        .parse::<ChannelId>()
        .or_else(|_| ChannelId::parse_direct_message(&mention.channel))
    else {
        return Parsed::Dropped(REASON_UNSUPPORTED_EVENT);
    };
    Parsed::Asked(Asked {
        team_id,
        event_id,
        user,
        text: mention.text,
        channel,
        thread_ts: mention.thread_ts.unwrap_or_else(|| mention.ts.clone()),
        ts: mention.ts,
    })
}

fn parse_direct_message(team_id: String, event_id: String, msg: DirectMessage) -> Parsed {
    if msg.channel_type.as_deref() != Some("im") {
        return Parsed::Dropped(REASON_UNSUPPORTED_EVENT);
    }
    if msg.subtype.is_some() {
        return Parsed::Dropped(REASON_BOT_MESSAGE);
    }
    let Some(user) = msg.user.filter(|user| !user.is_empty()) else {
        return Parsed::Dropped(REASON_UNREADABLE);
    };
    if team_id.is_empty() || event_id.is_empty() || msg.ts.is_empty() {
        return Parsed::Dropped(REASON_UNREADABLE);
    }
    let Ok(channel) = ChannelId::parse_direct_message(&msg.channel) else {
        return Parsed::Dropped(REASON_UNSUPPORTED_EVENT);
    };
    Parsed::Asked(Asked {
        team_id,
        event_id,
        user,
        text: msg.text,
        channel,
        thread_ts: msg.thread_ts.unwrap_or_else(|| msg.ts.clone()),
        ts: msg.ts,
    })
}

/// The mention's text with the leading bot mention removed.
pub(crate) fn without_bot_mention(text: &str) -> &str {
    let text = text.trim_start();
    text.strip_prefix(MENTION_OPEN)
        .and_then(|rest| rest.split_once(MENTION_CLOSE))
        .map_or(text, |(_bot, asked)| asked.trim_start())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parse_handles_dm_and_invalid_mention_and_direct_message_fields() {
        let dm_mention = json!({"type":"event_callback","team_id":"T1","event_id":"E1","event":{"type":"app_mention","user":"U1","text":"hi","ts":"1.0","channel":"D12345678"}});
        assert!(matches!(parse(dm_mention), Parsed::Asked(_)));

        let bad_chan = json!({"type":"event_callback","team_id":"T1","event_id":"E1","event":{"type":"app_mention","user":"U1","text":"hi","ts":"1.0","channel":"X12345678"}});
        assert!(matches!(
            parse(bad_chan),
            Parsed::Dropped(REASON_UNSUPPORTED_EVENT)
        ));

        let no_user_dm = json!({"type":"event_callback","team_id":"T1","event_id":"E1","event":{"type":"message","channel_type":"im","text":"hi","ts":"1.0","channel":"D12345678"}});
        assert!(matches!(
            parse(no_user_dm),
            Parsed::Dropped(REASON_UNREADABLE)
        ));

        let no_team_dm = json!({"type":"event_callback","team_id":"","event_id":"E1","event":{"type":"message","channel_type":"im","user":"U1","text":"hi","ts":"1.0","channel":"D12345678"}});
        assert!(matches!(
            parse(no_team_dm),
            Parsed::Dropped(REASON_UNREADABLE)
        ));

        let bad_dm_chan = json!({"type":"event_callback","team_id":"T1","event_id":"E1","event":{"type":"message","channel_type":"im","user":"U1","text":"hi","ts":"1.0","channel":"C12345678"}});
        assert!(matches!(
            parse(bad_dm_chan),
            Parsed::Dropped(REASON_UNSUPPORTED_EVENT)
        ));

        // Human OAuth user-token `chat.postMessage` attaches `bot_id` alongside
        // the human's `user` ID; our own bot replies are still blocked downstream
        // by `spoken_by_us()` and `subtype: "bot_message"` is dropped here.
        let user_token_dm = json!({"type":"event_callback","team_id":"T1","event_id":"E2","event":{"type":"message","channel_type":"im","user":"U1","bot_id":"B99","text":"hi","ts":"2.0","channel":"D12345678"}});
        assert!(matches!(parse(user_token_dm), Parsed::Asked(_)));

        let bot_subtype_dm = json!({"type":"event_callback","team_id":"T1","event_id":"E3","event":{"type":"message","channel_type":"im","user":"U1","subtype":"bot_message","text":"hi","ts":"3.0","channel":"D12345678"}});
        assert!(matches!(
            parse(bot_subtype_dm),
            Parsed::Dropped(REASON_BOT_MESSAGE)
        ));
    }
}
