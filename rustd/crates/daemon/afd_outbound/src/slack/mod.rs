//! Putting a fleet's answer back in the Slack thread the question came from.
//!
//! `chat.postMessage`, threaded under the mention that started the run. Two
//! inputs, from two places: the channel, the reply thread and the answer come
//! off the queue — the destination is the one the producer recorded when the
//! question arrived — and the bot token comes from the workspace's sealed
//! grant.
//!
//! # Both wire shapes are `serde` types, not field lookups
//!
//! The destination (`afd_connector::slack::Thread`, the one type the mention
//! producer writes and this reads) and Slack's answer are each a struct with
//! `Deserialize` on it, so the shape is stated once and the
//! "present but empty", "present but not a string" and "absent" cases are the
//! deserializer's problem rather than three hand-written guards that have to
//! agree.
//!
//! # Everything is a verdict, nothing is an error
//!
//! Reading either input can fail, and so can the POST. None of it returns
//! `Err`: the worker's only useful question is whether to try again, and
//! [`Verdict`] answers exactly that. An unreadable address and a revoked token
//! are `Permanent` for the same reason — the answer has nowhere to go and no
//! retry changes that. A vault that would not answer is `Retryable`, because
//! it is a blip rather than a fact about the job. The address is read first,
//! from the job alone, so a job that names nowhere costs no read and no
//! request.
//!
//! # No pool connection rides the vendor call
//!
//! A pool slot must never ride an HTTP call to somebody else's server. Slack
//! being slow would otherwise hold a Postgres connection for the length of its
//! outage. The poster holds no pool of its own: the token read borrows the
//! grant store's connection and returns it before [`SlackPoster::post`] is
//! entered — which the types enforce, since `post` never receives one.
//!
//! # A repeat looks before it posts
//!
//! `chat.postMessage` has no idempotency key, so every answer is posted
//! carrying its [`AnswerMarker`] as message metadata, and a repeat attempt
//! ([`Deliver::redeliver`]) first asks the thread whether that marker is
//! already there — see `afd_connector::slack::holds_answer` for what the
//! check can and cannot promise.
//!
//! # Every text goes out literal
//!
//! [`SlackPoster::post`] escapes the text it sends (`escape`) and leaves the
//! job's answer as the fleet wrote it, so an answer that names the channel
//! shows the name and pages nobody.

use crate::delivery::Outgoing;
use af_crypto::secret::SecretString;
use afd_connector::slack::{AnswerMarker, Destination, Part, Stamp};
use afd_connector::{Grants, Provider};
use serde::{Deserialize, Serialize};

use crate::poster::{Deliver, Verdict};

mod channel;
mod escape;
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
/// `afd_connector::slack::ANSWER_CHECK_DEADLINE` and then this — and the pair
/// has to leave room inside `JOIN_TIMEOUT`.
pub const POST_DEADLINE: std::time::Duration = std::time::Duration::from_secs(5);

/// What a JSON request body is sent as.
///
/// Spelled rather than reached through `RequestBuilder::json`, because this
/// workspace resolves `reqwest` WITHOUT its `json` feature — see the note at
/// `afd_connector::exchange`, which declined to turn one on for one call site.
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
const REASON_TOKEN_LOAD_FAILED: &str = "slack_post_token_load_failed";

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
    /// Which answer this is, so a repeat can find it in the thread.
    metadata: Stamp<'a>,
}

const REASON_ACCESS_RESTRICTED: &str = "fleet_access_restricted";
const NAMESPACE_VAULT: &str = "vault";

const CHECK_FLEET_RESTRICTED: &str = include_str!("sql/check_fleet_restricted.sql");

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
    /// [`afd_connector::slack::ANSWER_CHECK_DEADLINE`].
    pub answer_check: std::time::Duration,
}

impl Default for Deadlines {
    fn default() -> Self {
        Self {
            post: POST_DEADLINE,
            answer_check: afd_connector::slack::ANSWER_CHECK_DEADLINE,
        }
    }
}

impl SlackPoster {
    /// Binds the poster to the grant store and an HTTP client.
    ///
    /// `api_base` is [`afd_connector::slack::SLACK_API_BASE`] in a
    /// deployment and a loopback in a test, so a test reaches a real socket
    /// without reaching Slack. The client is shared with the rest of the
    /// workspace rather than built here, so a connector adds no second HTTP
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
        let workspace = &job.workspace_id;

        if let Some(database) = &self.database {
            let restricted = match database.acquire().await {
                Ok(mut conn) => sqlx::query_scalar::<_, bool>(CHECK_FLEET_RESTRICTED)
                    .bind(&job.fleet_id)
                    .bind(NAMESPACE_VAULT)
                    .bind(Provider::Slack.id())
                    .fetch_one(conn.as_mut())
                    .await
                    .map_err(|_query_err| {
                        failed(job, REASON_TOKEN_LOAD_FAILED, Verdict::Retryable)
                    })?,
                Err(_) => return Err(failed(job, REASON_TOKEN_LOAD_FAILED, Verdict::Retryable)),
            };
            if restricted {
                return Err(failed(job, REASON_ACCESS_RESTRICTED, Verdict::Permanent));
            }
        }

        // No handle, no token in it, or one that will not open: disconnected,
        // uninstalled, malformed, or sealed under another key. Retryable, so a
        // reconnect inside the lanes' cycle budget delivers.
        let Ok(Some(identity)) = self.grants.bot_identity(workspace, Provider::Slack).await else {
            return Err(failed(job, REASON_TOKEN_LOAD_FAILED, Verdict::Retryable));
        };

        let marker = AnswerMarker {
            fleet_id: job.fleet_id.clone().into(),
            turn_id: job.turn_id.clone().into(),
            part: part.cloned(),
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
        let text = escape::literal(&job.answer);
        // Strings and the marker's strings cannot fail to serialize; an empty
        // body on that unreachable arm is refused by Slack, never a delivery.
        let body = serde_json::to_vec(&Message {
            channel: &inputs.destination.channel_id,
            thread_ts: inputs.destination.thread_ts.as_deref(),
            text: &text,
            metadata: inputs.marker.metadata(),
        })
        .unwrap_or_default();

        let started = std::time::Instant::now();
        let response = self
            .http
            .post(format!("{}{METHOD_POST_MESSAGE}", self.api_base))
            .bearer_auth(inputs.token.expose())
            .header(http::header::CONTENT_TYPE, CONTENT_TYPE_JSON)
            .timeout(self.deadlines.post)
            .body(body)
            .send()
            .await;

        let Ok(response) = response else {
            // Transport, DNS, a fired deadline. All the same answer: Slack was
            // not reached, so nothing was said and saying it again may work.
            return failed(job, "slack_post_transport_failed", Verdict::Retryable);
        };
        let status = response.status().as_u16();
        let payload = response.text().await.unwrap_or_default();
        let verdict = classify(status, &payload)
            .unwrap_or_else(|(reason, verdict)| failed(job, reason, verdict));
        if verdict == Verdict::Delivered {
            crate::marker::log_delivered(
                "slack",
                &job.workspace_id,
                "post",
                crate::marker::elapsed_ms(started),
            );
        }
        verdict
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
    /// holds a message carrying that marker.
    pub(crate) async fn redeliver_part(&self, job: &Outgoing, part: Option<&Part>) -> Verdict {
        let inputs = match self.inputs(job, part).await {
            Ok(inputs) => inputs,
            Err(verdict) => return verdict,
        };
        let held = match inputs.author.as_deref() {
            Some(author) => afd_connector::slack::holds_answer(
                afd_connector::slack::Check {
                    client: &self.http,
                    api_base: &self.api_base,
                    token: &inputs.token,
                    destination: &inputs.destination,
                },
                &inputs.marker,
                author,
                self.deadlines.answer_check,
            )
            .await
            .map_err(afd_connector::slack::Unavailable::as_str),
            None => Err(REASON_BOT_USER_UNRECORDED),
        };
        // Hoisted: see the `tracing` note in the workspace Cargo.toml.
        let workspace_id = job.workspace_id.as_str();
        let fleet_id = job.fleet_id.as_str();
        match held {
            Ok(true) => {
                tracing::info!(workspace_id, fleet_id, event = EVENT_ALREADY_IN_THREAD);
                Verdict::Delivered
            }
            Ok(false) => self.post(job, &inputs).await,
            Err(reason) => {
                // The code `failed` stamps on every other vendor failure, so
                // this line joins them for the same workspace.
                let error_code = af_core::error_code::CONNECTOR_VENDOR_DEADLINE.as_str();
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
