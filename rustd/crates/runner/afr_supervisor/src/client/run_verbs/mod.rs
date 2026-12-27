//! The schedules, messages, fleets, triggers and access verbs, typed: the
//! paths under one held run, the bodies carrying its fence, and the query a
//! read or a delete carries it in instead.
//!
//! Split from [`super`] because these are the run's verbs a run's tools
//! drive, where the rest are the supervisor's own duties.

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_core::paging::{QUERY_LIMIT, QUERY_STARTING_AFTER};
use af_crypto::entropy::Entropy;
use af_wire::message_verb::MessageRequest;
use af_wire::paths;
use af_wire::schedule_verb::{QUERY_FENCING_TOKEN, TimerCreateRequest};
use af_wire::steer_verb::FleetSteerRequest;
use afr_tools::FleetsCall;
use afr_tools::ScheduleCall;
use bytes::Bytes;
use serde::Serialize;
use url::form_urlencoded::Serializer;

use super::{Body, ControlPlane, Verb, run_path};
use crate::error::Result;

mod access;
mod notify;
mod subagents;
mod web;

impl ControlPlane {
    /// Sends one schedules call for the fleet `run_id` runs, fenced by
    /// `fencing_token`.
    ///
    /// # Errors
    /// A refusal, or a transport failure. A create, an edit and a run-now
    /// name their call's item and are retried as a blip allows; a read or a
    /// delete is one attempt, and the model decides whether to try again.
    pub(crate) async fn schedules(
        &self,
        run_id: &Uuid7,
        fencing_token: u64,
        call: ScheduleCall<'_>,
    ) -> Result<Body> {
        let collection = run_path(run_id, paths::RUN_TIMERS_SUFFIX);
        match call {
            ScheduleCall::Create {
                call_number,
                prompt,
                duration_seconds,
                timer_condition,
                cancel_sender_id,
                cron_expression,
                timezone,
                exact_timing,
                max_iterations,
                daemon,
            } => {
                let item_id = minted()?;
                let body = TimerCreateRequest {
                    fencing_token,
                    item_id: Cow::Borrowed(item_id.as_str()),
                    call_number,
                    prompt: Cow::Borrowed(prompt),
                    duration_seconds,
                    timer_condition,
                    cancel_sender_id: cancel_sender_id.map(Cow::Borrowed),
                    cron_expression: cron_expression.map(Cow::Borrowed),
                    timezone: timezone.map(Cow::Borrowed),
                    exact_timing,
                    max_iterations,
                    daemon,
                };
                self.once(Verb::TimerCreate, collection, &body).await
            }
            ScheduleCall::List { starting_after } => {
                let path = fenced(&collection, fencing_token, Page::after(starting_after));
                self.retrying(|| self.send(Verb::TimerList, path.clone(), None))
                    .await
            }
            ScheduleCall::Cancel { timer_id } => {
                let path = member(&collection, timer_id, None);
                let path = fenced(&path, fencing_token, Page::default());
                self.retrying(|| self.send(Verb::TimerCancel, path.clone(), None))
                    .await
            }
        }
    }

    /// Posts one line to the thread of the event `run_id` runs, for the
    /// run's call `call_number`.
    ///
    /// # Errors
    /// A refusal, or a transport failure once retries are spent. A retry
    /// names the same item, so a line that landed and lost its answer is
    /// answered again, not posted twice.
    pub(crate) async fn message(
        &self,
        run_id: &Uuid7,
        fencing_token: u64,
        call_number: u64,
        text: &str,
        channel: Option<&str>,
    ) -> Result<Body> {
        let item_id = minted()?;
        let body = MessageRequest {
            fencing_token,
            item_id: Cow::Borrowed(item_id.as_str()),
            call_number,
            text: Cow::Borrowed(text),
            channel: channel.map(Cow::Borrowed),
        };
        let path = run_path(run_id, paths::RUN_MESSAGES_SUFFIX);
        let bytes = Bytes::from(serde_json::to_vec(&body).map_err(crate::error::encode)?);
        self.retrying_when(
            || self.send(Verb::Message, path.clone(), Some(bytes.clone())),
            |error| error.is_retryable() && error.problem_code().is_none(),
        )
        .await
    }

    /// Sends one effect's `body`, retried as a blip allows: the body names
    /// the call's item, so `agentsfleetd` answers a retry with the first
    /// result and acts once.
    async fn once<T: Serialize + Sync>(
        &self,
        verb: Verb,
        path: Cow<'static, str>,
        body: &T,
    ) -> Result<Body> {
        self.send_json_retrying(verb, path, body).await
    }

    /// Reads the workspace's fleets, or one fleet's events, for the fleet
    /// `run_id` runs, fenced by `fencing_token` in the query.
    ///
    /// # Errors
    /// A refusal, or a transport failure once transient retries are spent.
    pub(crate) async fn fleets(
        &self,
        run_id: &Uuid7,
        fencing_token: u64,
        call: FleetsCall<'_>,
    ) -> Result<Body> {
        let collection = run_path(run_id, paths::RUN_FLEETS_SUFFIX);
        match call {
            FleetsCall::List {
                limit,
                starting_after,
            } => {
                let page = Page {
                    limit,
                    starting_after,
                };
                let path = fenced(&collection, fencing_token, page);
                self.retrying(|| self.send(Verb::FleetList, path.clone(), None))
                    .await
            }
            FleetsCall::Events {
                fleet,
                limit,
                starting_after,
            } => {
                let events = member(&collection, fleet, Some(paths::FLEET_TURNS_SUFFIX));
                let page = Page {
                    limit,
                    starting_after,
                };
                let path = fenced(&events, fencing_token, page);
                self.retrying(|| self.send(Verb::FleetTurns, path.clone(), None))
                    .await
            }
        }
    }

    /// Puts `text` on `fleet` for the fleet `run_id` runs.
    ///
    /// # Errors
    /// A refusal, or a transport failure; never retried by the supervisor:
    /// a resend of the same words is the model's, and the daemon answers it
    /// with the first event.
    pub(crate) async fn fleet_steer(
        &self,
        run_id: &Uuid7,
        fencing_token: u64,
        fleet: &Uuid7,
        text: &str,
    ) -> Result<Body> {
        let body = FleetSteerRequest {
            fencing_token,
            fleet_id: Cow::Borrowed(fleet.as_str()),
            text: Cow::Borrowed(text),
        };
        let path = run_path(run_id, paths::RUN_STEERS_SUFFIX);
        self.send_json(Verb::FleetSteer, path, &body).await
    }
}

/// The keyset page a runs read asks for; empty for every other read.
#[derive(Debug, Clone, Copy, Default)]
struct Page<'a> {
    limit: Option<u32>,
    starting_after: Option<&'a str>,
}

impl<'a> Page<'a> {
    /// The page after the one that named `starting_after`, or the first, of as
    /// many rows as the daemon answers unasked.
    const fn after(starting_after: Option<&'a str>) -> Self {
        Self {
            limit: None,
            starting_after,
        }
    }
}

/// One member under a run's collection — a schedule, or a fleet — and a
/// segment beneath it.
fn member(collection: &str, schedule: &Uuid7, suffix: Option<&str>) -> Cow<'static, str> {
    Cow::Owned(suffix.map_or_else(
        || format!("{collection}/{schedule}"),
        |suffix| format!("{collection}/{schedule}/{suffix}"),
    ))
}

/// `path` with the fence, and any page, as its query: encoded, because a page
/// cursor is the model's text.
fn fenced(path: &str, fencing_token: u64, page: Page<'_>) -> Cow<'static, str> {
    let mut query = Serializer::new(String::new());
    query.append_pair(QUERY_FENCING_TOKEN, &fencing_token.to_string());
    if let Some(limit) = page.limit {
        query.append_pair(QUERY_LIMIT, &limit.to_string());
    }
    if let Some(after) = page.starting_after {
        query.append_pair(QUERY_STARTING_AFTER, after);
    }
    Cow::Owned(format!("{path}?{}", query.finish()))
}

/// A fresh item id for one call, sent again on each of its retries.
fn minted() -> Result<Uuid7> {
    Ok(Entropy::new().uuid7(af_core::clock::now())?)
}

#[cfg(test)]
mod tests;
