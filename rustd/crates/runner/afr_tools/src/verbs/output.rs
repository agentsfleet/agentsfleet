//! `output_set`: the fleet sets or clears where its proactive turns report.

use std::borrow::Cow;

use af_wire::output_verb::{OutputMode, SetOutputRequest};
use garde::Validate as _;
use guffbolt::ToolOutput;
use schemars::JsonSchema;
use serde::Deserialize;

use super::answered_with;
use crate::catalog::{Entry, OUTPUT_SET};
use crate::handler::Handler;
use crate::runtime::{ToolContext, ToolErrorCode};

/// Delivery cadence accepted by the `output_set` tool schema.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Mode {
    /// Deliver every proactive turn to the configured destination.
    Always,
    /// Skip delivery when a proactive turn opens with `NO_ACTION`.
    QuietOk,
}

impl From<Mode> for OutputMode {
    fn from(mode: Mode) -> Self {
        match mode {
            Mode::Always => Self::Always,
            Mode::QuietOk => Self::QuietOk,
        }
    }
}

/// `output_set`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    /// Connected provider slug (`slack`, `github`, `linear`, `jira`, `zoho`),
    /// or `null` / omitted together with `address` to clear the destination.
    provider: Option<String>,
    /// Provider-specific destination address (e.g. Slack channel ID `C01234567`),
    /// or `null` / omitted together with `provider` to clear.
    address: Option<String>,
    /// Delivery cadence: `always` (default) delivers every proactive turn;
    /// `quiet_ok` skips delivery when the turn opens with `NO_ACTION`.
    mode: Option<Mode>,
}

/// Sets or clears where proactive schedules, webhooks, and durable task reports post.
#[derive(Debug)]
pub(crate) struct OutputSet;

#[async_trait::async_trait]
impl Handler for OutputSet {
    const GUIDANCE: &'static str = "Use output_set to configure where proactive runs (schedules, \
        webhooks, durable task reports) deliver answers when no chat thread originated the turn. \
        Pass a connected provider (`slack`, `github`, `linear`, `jira`, `zoho`) and its address \
        (such as a Slack channel ID), plus optional mode (`always` or `quiet_ok`). Omit both \
        provider and address to clear the output destination.";
    const ENTRY: &'static Entry = &OUTPUT_SET;
    const DESCRIPTION: &'static str = "Set or clear this fleet's proactive output destination. \
        Proactive turns (schedules, timers, webhooks, durable task reports) deliver their answers \
        here when they have no originating reply thread. Set mode to `quiet_ok` to skip delivery \
        when a run emits `NO_ACTION`. Pass neither provider nor address to clear.";
    type Arguments = Request;

    async fn run(&self, arguments: Request, context: ToolContext<'_, '_>) -> ToolOutput {
        let request = SetOutputRequest {
            fencing_token: 0,
            provider: arguments.provider.as_deref().map(Cow::Borrowed),
            address: arguments.address.as_deref().map(Cow::Borrowed),
            mode: arguments.mode.map(Into::into),
        };
        if let Err(report) = request.validate() {
            return ToolOutput::failed(ToolErrorCode::InvalidArguments, &report.to_string());
        }
        answered_with(context.run.verbs.set_output(request).await, |saved| match (
            saved.output_provider.as_deref(),
            saved.output_address.as_deref(),
            saved.output_mode,
        ) {
            (Some(provider), Some(address), Some(mode)) => ToolOutput::succeeded(format!(
                "Proactive reports will now deliver to {provider}:{address} (mode: {}).",
                mode.as_str()
            )),
            _ => ToolOutput::succeeded("Cleared this fleet's proactive output destination."),
        })
    }
}
