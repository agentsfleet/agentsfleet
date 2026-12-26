//! Whether an answer this daemon owes is already in its thread.
//!
//! `chat.postMessage` has no idempotency key. When Slack takes a post and the
//! reply is lost — a dropped connection, a deadline that fires after Slack
//! wrote the message — the poster reads a transport failure, retries, and the
//! thread gets the answer twice. So every answer is posted carrying a marker,
//! Slack's message metadata naming the fleet and the event it answers, and a
//! poster that is not sure its earlier attempt failed asks the thread first.
//!
//! # What the check can and cannot do
//!
//! It can only SKIP a post, and only on seeing this answer's own marker,
//! posted by this daemon's own bot: any app in a channel can post metadata,
//! and one that copied a marker must not be able to silence an answer. A
//! thread it cannot read — a private channel the grant holds no
//! `groups:history` for, a Slack that is down, a deadline — answers
//! [`Unavailable`], and the caller posts anyway: the answer is owed to a
//! person, and at-least-once is the direction that loses nothing.
//!
//! The read starts shortly before the question was admitted rather than at
//! the thread's first message, so an incident thread hundreds of replies long
//! costs one page, and it runs under [`ANSWER_CHECK_DEADLINE`] rather than the
//! mention's three-second window.

use std::collections::BTreeSet;
use std::ops::ControlFlow;
use std::time::Duration;

use af_crypto::secret::SecretString;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::replies::{METHOD_CONVERSATIONS_REPLIES, Posted, walk};
use super::{Destination, Unavailable};

/// The metadata event type every answer this daemon posts carries.
pub const ANSWER_EVENT_TYPE: &str = "agentsfleet_answer";

/// The metadata event type every interim line carries.
///
/// Its own type rather than the answer's with a field beside it: a reader that
/// predates interim lines checks the type first, so it can never take a line
/// for the answer and skip the answer it still owes.
pub const INTERIM_EVENT_TYPE: &str = "agentsfleet_interim";

/// How long the whole check may take, every page included.
///
/// Its own bound rather than the mention reader's, which is sized to Slack's
/// three-second delivery window; the outbound worker has no such window. A
/// repeat is this plus the poster's own post deadline, and the pair stays
/// under the ten seconds a shutdown waits for an attempt in flight.
// limit: CN05
pub const ANSWER_CHECK_DEADLINE: Duration = Duration::from_secs(3);

/// How far before the question's turn the read starts, in seconds.
///
/// The event id's instant is this daemon's clock and a message's `ts` is
/// Slack's; five minutes covers any skew between the two by a wide margin
/// and still spares an old thread every page before it.
const CLOCK_SKEW_SECONDS: i64 = 300;

/// Milliseconds in a second, for reading the instant an event id opens with.
const MILLIS_PER_SECOND: i64 = 1_000;

/// Which owed answer a posted message is: the delivery's own key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnswerMarker {
    /// The fleet that owes it.
    pub fleet_id: String,
    /// The event it answers.
    pub turn_id: String,
    /// Which interim line of the run this is, or `None` for the answer.
    ///
    /// A run may speak before it answers, and every line it says lands in the
    /// same thread under the same fleet and event. A line is stamped with
    /// [`INTERIM_EVENT_TYPE`], so a repeat of the answer never finds one, and
    /// its part tells two lines apart. Absent on the wire for the answer, so
    /// every marker posted before interim lines existed still reads as one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<Part>,
    /// Zero-based chunk index when a single answer splits across multiple
    /// consecutive Slack messages past Slack's 40,000-unit text limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunk: Option<usize>,
}

/// One interim line's place: the run that said it, and the call there that
/// said it.
///
/// The run is part of it because the call's number is the run's: a
/// reassigned run numbers its calls from one again, and its first line must
/// not read as the dead run's first. The call is what makes a retried call's
/// line the same line, so its repeat finds the first attempt's post.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    /// The run that posted the line.
    pub run_id: String,
    /// The number of the call in that run that said it, from one.
    pub line: u64,
}

impl AnswerMarker {
    /// Returns a marker for chunk `index` of a multi-part Slack message.
    #[must_use]
    pub fn for_chunk(&self, index: usize) -> Self {
        Self {
            fleet_id: self.fleet_id.clone(),
            turn_id: self.turn_id.clone(),
            part: self.part.clone(),
            chunk: Some(index),
        }
    }

    /// The `metadata` argument `chat.postMessage` takes for this message.
    #[must_use]
    pub const fn metadata(&self) -> Stamp<'_> {
        Stamp {
            event_type: self.event_type(),
            event_payload: self,
        }
    }

    /// The stamp's type: an interim line's, or the answer's.
    const fn event_type(&self) -> &'static str {
        if self.part.is_some() {
            INTERIM_EVENT_TYPE
        } else {
            ANSWER_EVENT_TYPE
        }
    }
}

/// One answer's metadata as it is posted: the marker itself is the payload,
/// so its keys are spelled once, by its own `Serialize`.
#[derive(Debug, Serialize)]
pub struct Stamp<'a> {
    event_type: &'static str,
    event_payload: &'a AnswerMarker,
}

/// Slack's message metadata as a read returns it.
///
/// The payload stays a JSON value, and both fields default, so another app's
/// metadata in the same thread, shaped however that app likes, never fails
/// the page it is on.
#[derive(Debug, Default, Deserialize)]
pub(super) struct MessageMetadata {
    #[serde(default)]
    event_type: String,
    #[serde(default)]
    event_payload: Value,
}

impl Posted {
    /// Parses this message's marker if it was posted by `author` and shares
    /// `marker`'s event type, fleet, turn, and interim part.
    pub(super) fn matching_marker(
        &self,
        marker: &AnswerMarker,
        author: &str,
    ) -> Option<AnswerMarker> {
        if self.user.as_deref() != Some(author) {
            return None;
        }
        let metadata = self.metadata.as_ref()?;
        if metadata.event_type != marker.event_type() {
            return None;
        }
        let posted = serde_json::from_value::<AnswerMarker>(metadata.event_payload.clone()).ok()?;
        (posted.fleet_id == marker.fleet_id
            && posted.turn_id == marker.turn_id
            && posted.part == marker.part)
            .then_some(posted)
    }

    /// Whether this message is the answer `marker` names, posted by `author`.
    pub(super) fn carries(&self, marker: &AnswerMarker, author: &str) -> bool {
        self.matching_marker(marker, author)
            .is_some_and(|posted| posted.chunk == marker.chunk)
    }
}

/// Where a thread check reads, and with what.
#[derive(Debug, Clone, Copy)]
pub struct Check<'a> {
    /// The client the read goes out on.
    pub client: &'a reqwest::Client,
    /// [`super::SLACK_API_BASE`] in a deployment.
    pub api_base: &'a str,
    /// The bot's token.
    pub token: &'a SecretString,
    /// The channel or thread to inspect for the marker.
    pub destination: &'a Destination,
}

/// Whether `thread` already holds the answer `marker` names.
///
/// Only a message `author` posted counts: the bot user the grant recorded.
/// Read through `check.api_base` ([`super::SLACK_API_BASE`] in a deployment)
/// under `deadline` (the deployment's `[apps.slack]
/// answer_check_timeout_seconds`), starting at [`since`] the marker's event,
/// and stopping at the first page that shows the marker.
///
/// # Errors
/// The [`Unavailable`] reason the thread could not be read for; the caller
/// posts anyway, as the module note says.
pub async fn holds_answer(
    check: Check<'_>,
    marker: &AnswerMarker,
    author: &str,
    deadline: Duration,
) -> Result<bool, Unavailable> {
    let Check {
        client,
        api_base,
        token,
        destination,
    } = check;
    let method = if destination.thread_ts.is_some() {
        METHOD_CONVERSATIONS_REPLIES
    } else {
        "/conversations.history"
    };
    let endpoint = format!("{api_base}{method}");
    let oldest = since(&marker.turn_id);
    let mut found = false;
    let read = walk(
        client,
        &endpoint,
        token.expose(),
        destination,
        oldest.as_deref(),
        |posted| {
            if posted.carries(marker, author) {
                found = true;
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
    );
    tokio::time::timeout(deadline, read)
        .await
        .unwrap_or(Err(Unavailable::Timeout))?;
    Ok(found)
}

/// Returns which chunk indices (`0..total_chunks`) of `marker` are already
/// posted in the thread by `author`, so multi-part retries resume cleanly from
/// the first missing chunk without reposting earlier chunks.
///
/// # Errors
/// The [`Unavailable`] reason the thread could not be read for.
pub async fn posted_chunks(
    check: Check<'_>,
    marker: &AnswerMarker,
    author: &str,
    total_chunks: usize,
    deadline: Duration,
) -> Result<BTreeSet<usize>, Unavailable> {
    let Check {
        client,
        api_base,
        token,
        destination,
    } = check;
    let method = if destination.thread_ts.is_some() {
        METHOD_CONVERSATIONS_REPLIES
    } else {
        "/conversations.history"
    };
    let endpoint = format!("{api_base}{method}");
    let oldest = since(&marker.turn_id);
    let mut found = BTreeSet::new();
    let read = walk(
        client,
        &endpoint,
        token.expose(),
        destination,
        oldest.as_deref(),
        |posted| {
            if let Some(matched) = posted.matching_marker(marker, author) {
                match matched.chunk {
                    None => {
                        found.extend(0..total_chunks);
                    }
                    Some(index) if index < total_chunks => {
                        found.insert(index);
                    }
                    Some(_) => {}
                }
                if found.len() >= total_chunks {
                    return ControlFlow::Break(());
                }
            }
            ControlFlow::Continue(())
        },
    );
    tokio::time::timeout(deadline, read)
        .await
        .unwrap_or(Err(Unavailable::Timeout))?;
    Ok(found)
}

/// The Slack timestamp a check of `turn_id`'s answer reads from:
/// [`CLOCK_SKEW_SECONDS`] before the instant the id encodes.
///
/// Extracts the 48-bit Unix millisecond timestamp from a canonical `UUIDv7`;
/// falls back to the legacy `{millis}-{seq}` format and returns `None` (full
/// thread scan) for any other shape.
fn since(turn_id: &str) -> Option<String> {
    let millis = if let Ok(uuid) = af_core::id::Uuid7::parse(turn_id) {
        let [b0, b1, b2, b3, b4, b5, ..] = uuid.to_bytes();
        let ms = u64::from_be_bytes([0, 0, b0, b1, b2, b3, b4, b5]);
        i64::try_from(ms).ok()?
    } else {
        let (raw, _sequence) = turn_id.split_once('-')?;
        raw.parse::<i64>().ok()?
    };
    let admitted = millis / MILLIS_PER_SECOND;
    let seconds = admitted.saturating_sub(CLOCK_SKEW_SECONDS).max(0);
    Some(format!("{seconds}.000000"))
}

#[cfg(test)]
mod tests;
