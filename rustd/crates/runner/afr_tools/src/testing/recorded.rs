//! The recording fakes: a run's verbs answering from a script, and what each
//! call asked, compared whole.

use std::borrow::Cow;
use std::sync::Mutex;

use af_core::id::Uuid7;
use af_wire::access_verb::AccessRequest;
use af_wire::durable_task::{
    DurableTaskBindingsInput, DurableTaskBindingsResponse, DurableTaskControlAction,
    DurableTaskControlResponse,
};
use af_wire::steer_verb::FleetSteerAccepted;
use af_wire::trigger_verb::TriggerVerifier;
use afr_memory::Loaded;

use crate::run::Run;
use crate::verbs::{
    AccessAnswer, FleetsCall, NewTrigger, RunVerbs, ScheduleCall, TriggerCall, Unanswered,
};

/// One call a tool made through the run's verbs, owned so a suite can read
/// it after the call returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Asked {
    /// A schedules call, field by field.
    Schedules(OwnedCall),
    /// A message, as the text that left the runner.
    Message(String),
    /// A fleets read, field by field.
    Fleets(OwnedFleetsCall),
    /// A steer, as the fleet asked and the text that left the runner.
    Steer {
        /// The fleet the work was put on.
        fleet: String,
        /// The text, as masked.
        text: String,
    },
    /// A triggers call, its trigger owned.
    Triggers(OwnedTriggerCall),
    /// An access request, as it left the runner.
    Access(AccessRequest<'static>),
    /// A binding, as it left the runner.
    Bindings(DurableTaskBindingsInput),
    /// A task lifecycle control, as it left the runner.
    Control {
        durable_task_id: String,
        action: DurableTaskControlAction,
    },
}

/// A [`TriggerCall`] with every field owned, compared whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OwnedTriggerCall {
    Add {
        call_number: u64,
        trigger: NewTrigger<'static>,
    },
    List,
    Remove(String),
}

/// `call` with every text it borrows owned.
fn owned_trigger(call: TriggerCall<'_>) -> OwnedTriggerCall {
    let text = |t: Option<Cow<'_, str>>| t.map(|s| Cow::Owned(s.into_owned()));
    let list = |xs: Option<Vec<Cow<'_, str>>>| {
        xs.map(|v| v.into_iter().map(|t| Cow::Owned(t.into_owned())).collect())
    };
    match call {
        TriggerCall::Add {
            call_number,
            trigger,
        } => OwnedTriggerCall::Add {
            call_number,
            trigger: NewTrigger {
                kind: trigger.kind,
                source: text(trigger.source),
                events: list(trigger.events),
                repositories: list(trigger.repositories),
                verifier: trigger.verifier.map(|v| TriggerVerifier {
                    scheme: Cow::Owned(v.scheme.into_owned()),
                    header: text(v.header),
                }),
                secret_name: text(trigger.secret_name),
                channel: text(trigger.channel),
            },
        },
        TriggerCall::List => OwnedTriggerCall::List,
        TriggerCall::Remove { trigger } => OwnedTriggerCall::Remove(trigger.as_str().to_owned()),
    }
}

/// A [`crate::verbs::FleetsCall`] with every field owned, compared whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OwnedFleetsCall {
    List {
        limit: Option<u32>,
        starting_after: Option<String>,
    },
    Events {
        fleet: String,
        limit: Option<u32>,
        starting_after: Option<String>,
    },
}

impl From<FleetsCall<'_>> for OwnedFleetsCall {
    fn from(call: FleetsCall<'_>) -> Self {
        match call {
            FleetsCall::List {
                limit,
                starting_after,
            } => Self::List {
                limit,
                starting_after: starting_after.map(str::to_owned),
            },
            FleetsCall::Events {
                fleet,
                limit,
                starting_after,
            } => Self::Events {
                fleet: fleet.as_str().to_owned(),
                limit,
                starting_after: starting_after.map(str::to_owned),
            },
        }
    }
}

/// A [`crate::verbs::ScheduleCall`] with every field owned, compared whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OwnedCall {
    Create {
        cron: String,
        timezone: Option<String>,
        message: String,
        once: bool,
    },
    List,
    Update {
        schedule: String,
        cron: Option<String>,
        timezone: Option<String>,
        message: Option<String>,
        paused: Option<bool>,
    },
    Delete(String),
    Run(String),
    Runs {
        schedule: String,
        limit: Option<u32>,
        starting_after: Option<String>,
    },
}

impl From<ScheduleCall<'_>> for OwnedCall {
    fn from(call: ScheduleCall<'_>) -> Self {
        let owned = |text: Option<&str>| text.map(str::to_owned);
        match call {
            ScheduleCall::Create {
                cron,
                timezone,
                message,
                once,
                ..
            } => Self::Create {
                cron: cron.to_owned(),
                timezone: owned(timezone),
                message: message.to_owned(),
                once,
            },
            ScheduleCall::List => Self::List,
            ScheduleCall::Update {
                schedule,
                cron,
                timezone,
                message,
                paused,
                ..
            } => Self::Update {
                schedule: schedule.as_str().to_owned(),
                cron: owned(cron),
                timezone: owned(timezone),
                message: owned(message),
                paused,
            },
            ScheduleCall::Delete { schedule } => Self::Delete(schedule.as_str().to_owned()),
            ScheduleCall::Run { schedule, .. } => Self::Run(schedule.as_str().to_owned()),
            ScheduleCall::Runs {
                schedule,
                limit,
                starting_after,
            } => Self::Runs {
                schedule: schedule.as_str().to_owned(),
                limit,
                starting_after: owned(starting_after),
            },
        }
    }
}

/// What a recorded binding answers with.
type Bound = Result<DurableTaskBindingsResponse<'static>, Unanswered>;
/// What a recorded task control answers with.
type Controlled = Result<DurableTaskControlResponse, Unanswered>;

/// Run verbs answering every call with `answer`, recording what was asked.
#[derive(Debug)]
pub(crate) struct RecordingVerbs {
    answer: Result<String, Unanswered>,
    delivered: Result<bool, Unanswered>,
    steered: Result<FleetSteerAccepted<'static>, Unanswered>,
    access: Result<AccessAnswer, Unanswered>,
    bound: Bound,
    controlled: Controlled,
    asked: Mutex<Vec<Asked>>,
}

/// The event a recorded steer answers with, unless a suite says otherwise.
pub(crate) const STEERED_EVENT: &str = "0190d5c2-7e1a-7000-8000-00000000e0f1";

impl RecordingVerbs {
    /// Verbs answering schedules calls with `answer` and messages with `delivered`.
    pub(crate) fn answering(
        answer: Result<String, Unanswered>,
        delivered: Result<bool, Unanswered>,
    ) -> Self {
        Self {
            answer,
            delivered,
            steered: Ok(FleetSteerAccepted {
                turn_id: Cow::Borrowed(STEERED_EVENT),
                replayed: false,
            }),
            access: Ok(AccessAnswer::Asked),
            bound: Err(Unanswered::Unreachable),
            controlled: Err(Unanswered::Unreachable),
            asked: Mutex::new(Vec::new()),
        }
    }

    pub(crate) fn granting(mut self, access: Result<AccessAnswer, Unanswered>) -> Self {
        self.access = access;
        self
    }

    pub(crate) fn binding(mut self, bound: Bound) -> Self {
        self.bound = bound;
        self
    }

    pub(crate) fn controlling(mut self, controlled: Controlled) -> Self {
        self.controlled = controlled;
        self
    }

    pub(crate) fn steering(
        mut self,
        steered: Result<FleetSteerAccepted<'static>, Unanswered>,
    ) -> Self {
        self.steered = steered;
        self
    }

    /// Everything asked so far, in order.
    pub(crate) fn asked(&self) -> Vec<Asked> {
        self.asked.lock().map_or_default(|asked| asked.clone())
    }

    fn record(&self, asked: Asked) {
        self.asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(asked);
    }
}

#[async_trait::async_trait]
impl RunVerbs for RecordingVerbs {
    async fn schedules(&self, call: ScheduleCall<'_>) -> Result<String, Unanswered> {
        self.record(Asked::Schedules(OwnedCall::from(call)));
        self.answer.clone()
    }

    async fn message(&self, _call_number: u64, text: &str) -> Result<bool, Unanswered> {
        self.record(Asked::Message(text.to_owned()));
        self.delivered
    }

    async fn fleets(&self, call: FleetsCall<'_>) -> Result<String, Unanswered> {
        self.record(Asked::Fleets(OwnedFleetsCall::from(call)));
        self.answer.clone()
    }

    async fn fleet_steer(
        &self,
        fleet: &Uuid7,
        text: &str,
    ) -> Result<FleetSteerAccepted<'static>, Unanswered> {
        self.record(Asked::Steer {
            fleet: fleet.as_str().to_owned(),
            text: text.to_owned(),
        });
        self.steered.clone()
    }

    async fn triggers(&self, call: TriggerCall<'_>) -> Result<String, Unanswered> {
        self.record(Asked::Triggers(owned_trigger(call)));
        self.answer.clone()
    }

    async fn access(&self, request: AccessRequest<'_>) -> Result<AccessAnswer, Unanswered> {
        self.record(Asked::Access(AccessRequest {
            fencing_token: request.fencing_token,
            call_number: request.call_number,
            name: request.name.map(|name| Cow::Owned(name.into_owned())),
            host: request.host,
            evidence: request.evidence,
            scope: request.scope,
        }));
        self.access
    }

    async fn durable_task_bindings(&self, input: DurableTaskBindingsInput) -> Bound {
        self.record(Asked::Bindings(input));
        self.bound.clone()
    }

    async fn durable_task_control(
        &self,
        durable_task_id: &str,
        action: DurableTaskControlAction,
    ) -> Controlled {
        self.record(Asked::Control {
            durable_task_id: durable_task_id.to_owned(),
            action,
        });
        self.controlled.clone()
    }
}

/// A run whose verbs are `verbs`, with empty memory and closed egress.
pub(crate) fn run_with(verbs: &dyn RunVerbs) -> Run<'_> {
    Run::new(Loaded::default(), af_egress::testing::closed(), verbs)
}
