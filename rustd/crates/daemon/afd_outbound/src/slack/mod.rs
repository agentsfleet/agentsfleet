//! Putting a fleet's answer back in the Slack thread the question came from.
//!
//! Posts via `chat.postMessage` threaded under the originating mention using
//! the destination recorded on the queue and the workspace's sealed bot token.
//! Every failure maps to a retry [`Verdict`] (`Permanent` for unreadable
//! address, restricted fleet, or revoked token; `Retryable` for transient
//! datastore or transport blips). No Postgres pool slot rides an outbound HTTP
//! call, repeats check for the [`AnswerMarker`] before reposting, and all text
//! is escaped literally so channel names never page anyone.

use std::collections::BTreeSet;

use crate::delivery::Outgoing;
use af_crypto::secret::SecretString;
use afd_app::slack::{AnswerMarker, Destination, Part, Stamp};
use afd_app::{Grants, Provider};
use serde::{Deserialize, Serialize};

use crate::poster::{Deliver, Verdict};

mod channel;
mod escape;
mod restriction;
mod verdict;

pub use self::channel::ChannelResolveFailure;

use self::verdict::{classify, destination, failed};

/// The method one answer is posted through.
const METHOD_POST_MESSAGE: &str = "/chat.postMessage";

/// How long one post may take before it is abandoned as retryable.
///
/// Invariant 4 — the deadline is at the call site. It also bounds a shutdown:
/// the worker finishes the attempt in flight before it stops, so the
/// supervisor's join waits out a repeat in the worst case — the thread check's
/// `afd_app::slack::ANSWER_CHECK_DEADLINE` and then this — and the pair
/// has to leave room inside `JOIN_TIMEOUT`.
// limit: CN04
pub const POST_DEADLINE: std::time::Duration = std::time::Duration::from_secs(5);

/// What a JSON request body is sent as.
///
/// Spelled rather than reached through `RequestBuilder::json`, because this
/// workspace resolves `reqwest` WITHOUT its `json` feature — see the note at
/// `afd_app::exchange`, which declined to turn one on for one call site.
const CONTENT_TYPE_JSON: &str = "application/json; charset=utf-8";

/// HTTP statuses that decide a verdict, named once each (RULE UFS).
const STATUS_OK: u16 = 200;
/// See [`STATUS_OK`].
const STATUS_TOO_MANY_REQUESTS: u16 = 429;
/// See [`STATUS_OK`].
const STATUS_SERVER_ERROR_FLOOR: u16 = 500;

/// Failure reasons reached from more than one site, named once each (RULE UFS).
///
/// Each covers several distinct causes on purpose: a caller does the same thing
/// with every one of them, and the verdict at the call site — not the reason —
/// is what separates a retry from a give-up.
pub(super) const REASON_TOKEN_LOAD_FAILED: &str = "slack_post_token_load_failed";

/// Logged when a job's address names nowhere this poster can post.
const REASON_ADDRESS_UNREADABLE: &str = "slack_post_address_unreadable";

/// Logged when a repeat found its answer already in the thread and posted
/// nothing.
const EVENT_ALREADY_IN_THREAD: &str = "slack_post_already_in_thread";

/// Logged when a repeat could not read the thread and posted anyway.
const EVENT_THREAD_CHECK_FAILED: &str = "slack_post_thread_check_failed";

/// Why a repeat could not check: the grant recorded no bot user, so no marker
/// in the thread can be proven this daemon's own.
const REASON_BOT_USER_UNRECORDED: &str = "bot_user_unrecorded";

/// What Slack answers a `chat.postMessage` with.
///
/// `ok` alone, because it is the only field that changes what happens next.
/// `#[serde(default)]` so a 200 that is JSON but not a Slack answer — a
/// proxy's error page, a captive portal — reads as NOT accepted rather than
/// failing to parse into something a caller might treat as success.
#[derive(Debug, Default, Deserialize)]
struct Accepted {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    error: Option<String>,
}

/// The body one answer is posted as.
///
/// A struct rather than `serde_json::json!` so the keys Slack expects are a
/// type, and `answer` — arbitrary model output — is escaped by `serde` on its
/// way out rather than interpolated.
#[derive(Debug, Serialize)]
struct Message<'a> {
    channel: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    thread_ts: Option<&'a str>,
    text: &'a str,
    /// Which answer this is, so a repeat can find it in the thread (each chunk
    /// of a multi-part reply carries its own chunk index).
    metadata: Stamp<'a>,
}

/// Posts a fleet's answer to Slack.
#[derive(Debug, Clone)]
pub struct SlackPoster {
    grants: Grants,
    database: Option<afd_db::Db>,
    http: reqwest::Client,
    api_base: String,
    deadlines: Deadlines,
}

/// How long a post and a thread check may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Deadlines {
    /// One post; see [`POST_DEADLINE`].
    pub post: std::time::Duration,
    /// One already-answered check; see
    /// [`afd_app::slack::ANSWER_CHECK_DEADLINE`].
    pub answer_check: std::time::Duration,
}

impl Default for Deadlines {
    fn default() -> Self {
        Self {
            post: POST_DEADLINE,
            answer_check: afd_app::slack::ANSWER_CHECK_DEADLINE,
        }
    }
}

impl SlackPoster {
    /// Binds the poster to the grant store and an HTTP client.
    ///
    /// `api_base` is [`afd_app::slack::SLACK_API_BASE`] in a
    /// deployment and a loopback in a test, so a test reaches a real socket
    /// without reaching Slack. The client is shared with the rest of the
    /// workspace rather than built here, so an app adds no second HTTP
    /// stack.
    #[must_use]
    pub fn new(grants: Grants, http: reqwest::Client, api_base: String) -> Self {
        Self {
            grants,
            database: None,
            http,
            api_base,
            deadlines: Deadlines::default(),
        }
    }

    /// Enables per-fleet `fleet.access_restrictions` enforcement before posting.
    #[must_use]
    pub fn with_restrictions(mut self, database: afd_db::Db) -> Self {
        self.database = Some(database);
        self
    }

    /// This poster under a deployment's own deadlines.
    #[must_use]
    pub const fn with_deadlines(mut self, deadlines: Deadlines) -> Self {
        self.deadlines = deadlines;
        self
    }

    /// Both inputs, the address first and from the job alone, and the marker
    /// `part` names: `None` for the answer, a line's place for an interim post.
    ///
    /// Answers a verdict directly on failure — see the module note on why
    /// nothing here is an error.
    async fn inputs(&self, job: &Outgoing, part: Option<&Part>) -> Result<Inputs, Verdict> {
        let destination = destination(job)?;
        restriction::check_unrestricted(self.database.as_ref(), job).await?;

        // No handle, no token in it, or one that will not open: disconnected,
        // uninstalled, malformed, or sealed under another key. Retryable, so a
        // reconnect inside the lanes' cycle budget delivers.
        let Ok(Some(identity)) = self
            .grants
            .bot_identity(&job.tenant_id, Provider::Slack)
            .await
        else {
            return Err(failed(job, REASON_TOKEN_LOAD_FAILED, Verdict::Retryable));
        };

        let marker = AnswerMarker {
            fleet_id: job.fleet_id.clone().into(),
            turn_id: job.turn_id.clone().into(),
            part: part.cloned(),
            chunk: None,
        };
        Ok(Inputs {
            destination,
            token: identity.token,
            author: identity.user_id,
            marker,
        })
    }

    /// The POST itself, with no pool connection held — see the module note.
    async fn post(&self, job: &Outgoing, inputs: &Inputs) -> Verdict {
        self.post_missing(job, inputs, &BTreeSet::new()).await
    }

    /// Posts every chunk of `job.answer` not already present in `skip`, sharing
    /// one [`Deadlines::post`] budget across all chunks so multi-part retries
    /// never exceed shutdown drain bounds or repost earlier chunks.
    async fn post_missing(
        &self,
        job: &Outgoing,
        inputs: &Inputs,
        skip: &BTreeSet<usize>,
    ) -> Verdict {
        let parts = escape::literal_parts(&job.answer);
        let multi_part = parts.len() > 1;
        let started = std::time::Instant::now();
        let deadline = started + self.deadlines.post;
        for (index, text) in parts.iter().enumerate() {
            if skip.contains(&index) {
                continue;
            }
            let Some(remaining) = deadline
                .checked_duration_since(std::time::Instant::now())
                .filter(|duration| !duration.is_zero())
            else {
                return failed(job, "slack_post_transport_failed", Verdict::Retryable);
            };
            let chunk_marker = if multi_part {
                inputs.marker.for_chunk(index)
            } else {
                inputs.marker.clone()
            };
            // Strings and the marker's strings cannot fail to serialize; an empty
            // body on that unreachable arm is refused by Slack, never a delivery.
            let body = serde_json::to_vec(&Message {
                channel: &inputs.destination.channel_id,
                thread_ts: inputs.destination.thread_ts.as_deref(),
                text,
                metadata: chunk_marker.metadata(),
            })
            .unwrap_or_default();

            let response = self
                .http
                .post(format!("{}{METHOD_POST_MESSAGE}", self.api_base))
                .bearer_auth(inputs.token.expose())
                .header(http::header::CONTENT_TYPE, CONTENT_TYPE_JSON)
                .timeout(remaining)
                .body(body)
                .send()
                .await;

            let Ok(response) = response else {
                // Transport, DNS, a fired deadline. All the same answer: Slack was
                // not reached, so nothing was said and saying it again may work.
                return failed(job, "slack_post_transport_failed", Verdict::Retryable);
            };
            let status = response.status().as_u16();
            let retry_after = crate::marker::parse_retry_after(response.headers());
            let payload = response.text().await.unwrap_or_default();
            let verdict = classify(status, &payload).unwrap_or_else(|(reason, verdict)| {
                failed(
                    job,
                    reason,
                    crate::marker::with_retry_after(verdict, retry_after),
                )
            });
            if verdict != Verdict::Delivered {
                return verdict;
            }
        }
        crate::marker::log_delivered(
            "slack",
            &job.workspace_id,
            "post",
            crate::marker::elapsed_ms(started),
        );
        Verdict::Delivered
    }
}

impl SlackPoster {
    /// Posts `job` under the marker `part` names, once.
    pub(crate) async fn deliver_part(&self, job: &Outgoing, part: Option<&Part>) -> Verdict {
        match self.inputs(job, part).await {
            Ok(inputs) => self.post(job, &inputs).await,
            Err(verdict) => verdict,
        }
    }

    /// Posts `job` under the marker `part` names, unless the thread already
    /// holds every chunk carrying that marker.
    pub(crate) async fn redeliver_part(&self, job: &Outgoing, part: Option<&Part>) -> Verdict {
        let inputs = match self.inputs(job, part).await {
            Ok(inputs) => inputs,
            Err(verdict) => return verdict,
        };
        let total_chunks = escape::literal_parts(&job.answer).len();
        let posted = match inputs.author.as_deref() {
            Some(author) => {
                let check = afd_app::slack::Check {
                    client: &self.http,
                    api_base: &self.api_base,
                    token: &inputs.token,
                    destination: &inputs.destination,
                };
                if total_chunks == 1 {
                    afd_app::slack::holds_answer(
                        check,
                        &inputs.marker,
                        author,
                        self.deadlines.answer_check,
                    )
                    .await
                    .map(|held| {
                        if held {
                            BTreeSet::from([0])
                        } else {
                            BTreeSet::new()
                        }
                    })
                } else {
                    afd_app::slack::posted_chunks(
                        check,
                        &inputs.marker,
                        author,
                        total_chunks,
                        self.deadlines.answer_check,
                    )
                    .await
                }
                .map_err(afd_app::slack::Unavailable::as_str)
            }
            None => Err(REASON_BOT_USER_UNRECORDED),
        };
        // Hoisted: see the `tracing` note in the workspace Cargo.toml.
        let workspace_id = job.workspace_id.as_str();
        let fleet_id = job.fleet_id.as_str();
        match posted {
            Ok(already) if already.len() >= total_chunks => {
                tracing::info!(workspace_id, fleet_id, event = EVENT_ALREADY_IN_THREAD);
                Verdict::Delivered
            }
            Ok(already) => self.post_missing(job, &inputs, &already).await,
            Err(reason) => {
                // The code `failed` stamps on every other vendor failure, so
                // this line joins them for the same workspace.
                let error_code = af_core::error_code::APP_VENDOR_DEADLINE.as_str();
                {
                    let event = &EVENT_THREAD_CHECK_FAILED;
                    tracing::warn!(error_code, workspace_id, fleet_id, reason, event);
                };
                self.post(job, &inputs).await
            }
        }
    }
}

/// The answer: posted under the marker with no part.
impl Deliver for SlackPoster {
    fn deliver(&self, job: &Outgoing) -> impl Future<Output = Verdict> + Send {
        self.deliver_part(job, None)
    }

    fn redeliver(&self, job: &Outgoing) -> impl Future<Output = Verdict> + Send {
        self.redeliver_part(job, None)
    }
}

/// Everything one post needs, gathered before any vendor call begins.
#[derive(Debug)]
struct Inputs {
    destination: Destination,
    /// Still wrapped, so it zeroes on drop — see `Grants::bot_identity`.
    token: SecretString,
    /// The bot user the grant recorded: a marker counts only from it.
    author: Option<String>,
    /// Which answer this is, as the post carries it and a repeat looks for it.
    marker: AnswerMarker,
}

#[cfg(test)]
mod tests;
