//! What a tool asks `agentsfleetd` through the run's verbs: each call as a
//! value naming no fleet, because the fleet is always the run's.

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_wire::schedule_verb::TimerCancelCondition;
use af_wire::trigger_verb::{TriggerKind, TriggerVerifier};

/// One timers/schedules call, as the unified `schedule` tool asks it: the fleet
/// is the run's, so none names one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleCall<'a> {
    /// Arm a one-shot PostgreSQL timer or recurring cron for the fleet.
    Create {
        /// The call's number in its run, which names its item.
        call_number: u64,
        /// Prompt delivered when the timer fires.
        prompt: &'a str,
        /// Relative one-shot delay in seconds (mutually exclusive with `cron_expression`).
        duration_seconds: Option<u64>,
        /// Early-cancel condition (`never`, `any`, or `sender`).
        timer_condition: Option<TimerCancelCondition>,
        /// Required `UUIDv7` sender id when `timer_condition` is `sender`.
        cancel_sender_id: Option<&'a str>,
        /// Five-field cron expression (mutually exclusive with `duration_seconds`).
        cron_expression: Option<&'a str>,
        /// IANA timezone for `cron_expression`; UTC when absent.
        timezone: Option<&'a str>,
        /// Disable deterministic jitter on recurring crons.
        exact_timing: bool,
        /// Optional maximum recurring fire count.
        max_iterations: Option<u32>,
        /// Keep the recurring timer alive after its owning task completes.
        daemon: bool,
    },
    /// List active timers of the fleet.
    List,
    /// Cancel an armed timer of the fleet.
    Cancel {
        /// The timer identifier.
        timer_id: &'a Uuid7,
    },
}

/// One fleets read, as `fleet_activity` asks it: the workspace is the run's,
/// so none names one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FleetsCall<'a> {
    /// List the workspace's fleets, newest first.
    List {
        /// How many to read.
        limit: Option<u32>,
        /// The `next_cursor` of the page before.
        starting_after: Option<&'a str>,
    },
    /// Read one fleet's events, newest first.
    Events {
        /// The fleet.
        fleet: &'a Uuid7,
        /// How many to read.
        limit: Option<u32>,
        /// The `next_cursor` of the page before.
        starting_after: Option<&'a str>,
    },
}

/// A trigger as `trigger_add` asks for it: the triggers verb's body less the
/// run's fence and the call's item, which the supervisor adds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTrigger<'a> {
    /// What wakes the fleet.
    pub kind: TriggerKind,
    /// A webhook's source slug.
    pub source: Option<Cow<'a, str>>,
    /// The event names that wake the fleet; every event when absent.
    pub events: Option<Vec<Cow<'a, str>>>,
    /// The repositories whose App events wake the fleet, as `owner/name`.
    pub repositories: Option<Vec<Cow<'a, str>>>,
    /// A webhook's signing recipe, for a source outside the built-in registry.
    pub verifier: Option<TriggerVerifier<'a>>,
    /// The workspace vault key holding a webhook's signing secret.
    pub secret_name: Option<Cow<'a, str>>,
    /// A mention's channel.
    pub channel: Option<Cow<'a, str>>,
}

/// One triggers call, as a tool asks it: the fleet is the run's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TriggerCall<'a> {
    /// Add a trigger to the fleet.
    Add {
        /// The call's number in its run, which names its item.
        call_number: u64,
        /// The trigger.
        trigger: NewTrigger<'a>,
    },
    /// List every trigger of the fleet.
    List,
    /// Remove one trigger of the fleet.
    Remove {
        /// The trigger.
        trigger: &'a Uuid7,
    },
}

/// What one access request did, as `agentsfleetd` answered it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessAnswer {
    /// A card now waits on a person for this run's turn: the run ends
    /// waiting, and the person's Approve or Deny resumes it.
    Asked,
    /// The workspace's own connection already approved the request: the run
    /// ends waiting with no prompt to a person and resumes with the new access.
    Approved,
    /// The fleet's approved grant already covers the request.
    Covered,
    /// An earlier request's card for the same name still waits on a person.
    Pending,
}
