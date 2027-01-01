//! The runner plane's verbs.
//!
//! One module per verb, because a verb is the unit a reviewer reads. Inside
//! each, the decision is `afd_fleet`'s and the answer is this crate's: a
//! handler that held a request context, acquired a connection, ran statements
//! and wrote a response would leave no seam between deciding and answering,
//! and no way to test one without the other. Every function below is short
//! enough to read in one sitting for that reason, not by discipline.
//!
//! Registration is not here: it is a person creating a runner, so it lives with
//! the other runner-management handlers in `afd_api_operator`.

pub(crate) mod access;
#[cfg(feature = "openapi")]
mod access_schema;
pub(crate) mod artifact;
pub(crate) mod credential;
pub(crate) mod decisions;
pub(crate) mod durable_task_bindings;
pub(crate) mod durable_task_checkpoints;
pub(crate) mod durable_task_control;
pub(crate) mod durable_task_effects;
pub(crate) mod durable_task_files;
pub(crate) mod durable_task_input_receipts;
pub(crate) mod durable_task_inputs;
mod effect;
pub(crate) mod fleet_steer;
pub(crate) mod fleets;
pub(crate) mod memory;
pub(crate) mod message;
pub(crate) mod notify;
pub(crate) mod schedule;
pub(crate) mod schedule_edit;
pub(crate) mod schedule_run;
pub(crate) mod self_record;
pub(crate) mod stream;
pub(crate) mod subagents;
pub(crate) mod timers;
pub(crate) mod tool_call;
pub(crate) mod trigger;
pub(crate) mod web;
