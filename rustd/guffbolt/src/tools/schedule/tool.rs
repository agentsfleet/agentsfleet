//! `schedule`: unified one-shot sleep timer and recurring cron tool.
//!
//! One-shot timers (`duration_seconds`) yield the current turn by default
//! ([`ToolOutput::yield_turn`]) so the runtime settles the turn as
//! [`crate::Ending::Sleeping`] and releases compute until the timer fires or an
//! early-cancel condition triggers. Recurring crons (`cron_expression`) keep the
//! turn running by default unless `yield_turn: true` is explicitly passed.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{DONE, Scheduler, TimerRequest, answered};
use crate::tool::ToolOutput;
use crate::tools::{Context, Handler, code};

const DETAIL_PROMPT: &str = "prompt must hold text, with no NUL";
const DETAIL_MODE: &str = "specify exactly one of duration_seconds or cron_expression";
const DETAIL_DURATION: &str = "duration_seconds must be at least 1";
const DETAIL_SENDER_REQUIRED: &str = "cancel_sender_id is required when timer_condition is sender";
const DETAIL_SENDER_FORBIDDEN: &str =
    "cancel_sender_id is only allowed when timer_condition is sender";
const DETAIL_MAX_ITERATIONS: &str = "max_iterations must be at least 1";
const DETAIL_TIMER_ID: &str = "timer_id must be a non-empty timer identifier";
const DETAIL_LIST_EXTRA: &str = "list accepts only action and starting_after";
const DETAIL_AFTER_FORBIDDEN: &str = "starting_after is only accepted when action is list";
const DETAIL_CANCEL_EXTRA: &str = "cancel accepts only action and timer_id";

/// Action performed by the unified `schedule` tool.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleAction {
    /// Arm a one-shot timer or recurring cron (default when omitted).
    #[default]
    Create,
    /// List active timers and schedules.
    List,
    /// Cancel an armed timer by identifier.
    Cancel,
}

/// Early-cancel condition evaluated when an incoming message arrives before a
/// one-shot timer fires.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimerCondition {
    /// Never cancel early; always fire at the scheduled instant.
    #[default]
    Never,
    /// Cancel early when any incoming message arrives on the thread.
    Any,
    /// Cancel early when a message from `cancel_sender_id` arrives.
    Sender,
}

impl TimerCondition {
    /// Wire spelling of the condition.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::Any => "any",
            Self::Sender => "sender",
        }
    }
}

/// `schedule`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScheduleArguments {
    /// Operation to perform: `create` (default), `list`, or `cancel`.
    #[serde(default)]
    pub action: ScheduleAction,
    /// Prompt delivered when the timer or cron fires (required for `create`).
    #[serde(default)]
    pub prompt: Option<String>,
    /// One-shot delay in seconds, at least 1 (mutually exclusive with `cron_expression`).
    #[serde(default)]
    pub duration_seconds: Option<u64>,
    /// Early-cancel condition for one-shot timers (`never`, `any`, or `sender`).
    #[serde(default)]
    pub timer_condition: Option<TimerCondition>,
    /// Sender identifier required when `timer_condition` is `sender`.
    #[serde(default)]
    pub cancel_sender_id: Option<String>,
    /// Five-field cron expression (mutually exclusive with `duration_seconds`).
    #[serde(default)]
    pub cron_expression: Option<String>,
    /// IANA timezone for `cron_expression`; defaults to `UTC`.
    #[serde(default)]
    pub timezone: Option<String>,
    /// Disable deterministic jitter on recurring crons; fires on the exact boundary.
    #[serde(default)]
    pub exact_timing: Option<bool>,
    /// Optional maximum recurring fire count before the cron retires.
    #[serde(default)]
    pub max_iterations: Option<u32>,
    /// Keep a recurring cron alive after the current task finishes (default `false`).
    #[serde(default)]
    pub persistent: Option<bool>,
    /// Yield the current turn to sleep after arming (defaults to `true` for one-shot timers, `false` for recurring crons).
    #[serde(default)]
    pub yield_turn: Option<bool>,
    /// Timer identifier to cancel (required for `cancel`).
    #[serde(default)]
    pub timer_id: Option<String>,
    /// The `next_cursor` of an earlier `list`, to read the timers after it (accepted only for `list`).
    #[serde(default)]
    pub starting_after: Option<String>,
}

backed! {
    /// Arms, lists, or cancels one-shot sleep timers and recurring crons.
    Schedule over Scheduler
}

impl Handler for Schedule<'_> {
    const NAME: &'static str = "schedule";
    const DESCRIPTION: &'static str = "Arm a durable one-shot sleep timer (`duration_seconds`), \
        arm a recurring cron (`cron_expression`), list active timers (`action: \"list\"`, a page \
        at a time: pass a page's `next_cursor` as `starting_after` for the rest), or \
        cancel a timer (`action: \"cancel\"`, `timer_id`). One-shot timers yield the turn by \
        default so you release compute until the timer fires or an early-cancel message arrives.";
    const GUIDANCE: &'static str = "Use schedule with duration_seconds instead of sleeping in a \
        shell loop; set timer_condition to \"any\" or \"sender\" to wake early on replies, or \
        cron_expression for recurring checks.";
    const EXAMPLES: &'static [&'static str] = &[
        r#"{"duration_seconds":120,"prompt":"Check CI status","timer_condition":"any"}"#,
        r#"{"cron_expression":"0 9 * * 1","timezone":"UTC","prompt":"Weekly review"}"#,
        r#"{"action":"list"}"#,
        r#"{"action":"cancel","timer_id":"timer-1"}"#,
    ];
    type Arguments = ScheduleArguments;

    async fn run(&self, arguments: ScheduleArguments, context: Context<'_>) -> ToolOutput {
        if arguments.action != ScheduleAction::List && arguments.starting_after.is_some() {
            return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_AFTER_FORBIDDEN);
        }
        match arguments.action {
            ScheduleAction::List => self.run_list(&arguments).await,
            ScheduleAction::Cancel => self.run_cancel(&arguments, context).await,
            ScheduleAction::Create => self.run_create(&arguments, context).await,
        }
    }
}

impl Schedule<'_> {
    async fn run_list(&self, args: &ScheduleArguments) -> ToolOutput {
        if has_non_action_fields(args) {
            return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_LIST_EXTRA);
        }
        answered(self.backend.list(args.starting_after.as_deref()).await)
    }

    async fn run_cancel(&self, args: &ScheduleArguments, context: Context<'_>) -> ToolOutput {
        let Some(timer_id) = args.timer_id.as_deref().map(str::trim) else {
            return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_TIMER_ID);
        };
        if timer_id.is_empty() {
            return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_TIMER_ID);
        }
        if has_create_fields(args) {
            return ToolOutput::failed(code::INVALID_ARGUMENTS, DETAIL_CANCEL_EXTRA);
        }
        answered(self.backend.cancel(context.call_ref, timer_id).await)
    }

    async fn run_create(&self, args: &ScheduleArguments, context: Context<'_>) -> ToolOutput {
        let request = match validate_create(args, context.run_id) {
            Ok(request) => request,
            Err(detail) => return ToolOutput::failed(code::INVALID_ARGUMENTS, detail),
        };
        let is_one_shot = request.duration_seconds.is_some();
        let should_yield = args.yield_turn.unwrap_or(is_one_shot);
        match self.backend.create(context.call_ref, request).await {
            Ok(text) => {
                let body = if text.is_empty() {
                    DONE.to_owned()
                } else {
                    text
                };
                if should_yield {
                    ToolOutput::yield_turn(body)
                } else {
                    ToolOutput::succeeded(body)
                }
            }
            Err(refusal) => refusal.into(),
        }
    }
}

fn has_create_fields(args: &ScheduleArguments) -> bool {
    args.prompt.is_some()
        || args.duration_seconds.is_some()
        || args.timer_condition.is_some()
        || args.cancel_sender_id.is_some()
        || args.cron_expression.is_some()
        || args.timezone.is_some()
        || args.exact_timing.is_some()
        || args.max_iterations.is_some()
        || args.persistent.is_some()
        || args.yield_turn.is_some()
}

fn has_non_action_fields(args: &ScheduleArguments) -> bool {
    args.timer_id.is_some() || has_create_fields(args)
}

fn validate_create<'a>(
    args: &'a ScheduleArguments,
    run_id: &'a str,
) -> Result<TimerRequest<'a>, &'static str> {
    if args.timer_id.is_some() {
        return Err(DETAIL_MODE);
    }
    let prompt = args.prompt.as_deref().map_or("", str::trim);
    if prompt.is_empty() || prompt.contains('\0') {
        return Err(DETAIL_PROMPT);
    }
    match (args.duration_seconds, args.cron_expression.as_deref()) {
        (Some(duration), None) => one_shot(args, run_id, prompt, duration),
        (None, Some(cron)) => recurring(args, run_id, prompt, cron.trim()),
        _ => Err(DETAIL_MODE),
    }
}

/// A timer that fires once, `duration` seconds from now.
fn one_shot<'a>(
    args: &'a ScheduleArguments,
    run_id: &'a str,
    prompt: &'a str,
    duration: u64,
) -> Result<TimerRequest<'a>, &'static str> {
    if duration == 0 {
        return Err(DETAIL_DURATION);
    }
    let condition = args.timer_condition.unwrap_or(TimerCondition::Never);
    let cancel_sender_id = match (condition, args.cancel_sender_id.as_deref()) {
        (TimerCondition::Sender, Some(id)) if !id.trim().is_empty() => Some(id.trim()),
        (TimerCondition::Sender, _) => return Err(DETAIL_SENDER_REQUIRED),
        (_, Some(_)) => return Err(DETAIL_SENDER_FORBIDDEN),
        (_, None) => None,
    };
    Ok(TimerRequest {
        run_id,
        prompt,
        duration_seconds: Some(duration),
        timer_condition: Some(condition),
        cancel_sender_id,
        cron_expression: None,
        timezone: None,
        exact_timing: false,
        max_iterations: None,
        persistent: false,
    })
}

/// A timer that fires each time `cron` matches.
fn recurring<'a>(
    args: &'a ScheduleArguments,
    run_id: &'a str,
    prompt: &'a str,
    cron: &'a str,
) -> Result<TimerRequest<'a>, &'static str> {
    if cron.is_empty() {
        return Err(DETAIL_MODE);
    }
    if args.timer_condition.is_some() || args.cancel_sender_id.is_some() {
        return Err(DETAIL_SENDER_FORBIDDEN);
    }
    if matches!(args.max_iterations, Some(0)) {
        return Err(DETAIL_MAX_ITERATIONS);
    }
    Ok(TimerRequest {
        run_id,
        prompt,
        duration_seconds: None,
        timer_condition: None,
        cancel_sender_id: None,
        cron_expression: Some(cron),
        timezone: args.timezone.as_deref(),
        exact_timing: args.exact_timing.unwrap_or(false),
        max_iterations: args.max_iterations,
        persistent: args.persistent.unwrap_or(false),
    })
}
