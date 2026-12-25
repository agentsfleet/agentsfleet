//! Validation and summary mapping for runner-armed timers.

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_wire::schedule_verb::{TimerCancelCondition, TimerCreateRequest, TimerSummary};
use afd_cron::model::DEFAULT_TIMEZONE;
use afd_cron::timer::next_cron_fire;
use afd_cron::{CancelCondition, Timer, TimerType, validate};
use afd_http::handler::Refusal;
use afd_http::handler::parse_id;
use afd_http::handler::schedule::checked;
use jiff::SignedDuration;

const DETAIL_PROMPT: &str = "prompt must be 1 to 4096 characters with no NUL";
const DETAIL_MODE: &str = "Specify exactly one of duration_seconds or cron_expression";
const DETAIL_DURATION: &str = "duration_seconds must be between 1 and 31536000";
const DETAIL_SENDER_REQUIRED: &str =
    "cancel_sender_id must be a valid UUIDv7 when timer_condition is sender";
const DETAIL_SENDER_FORBIDDEN: &str =
    "cancel_sender_id is only allowed when timer_condition is sender";
const DETAIL_MAX_ITERATIONS: &str = "max_iterations must be at least 1";
const DETAIL_CRON_NEVER: &str = "cron_expression has no upcoming fire instant";

/// Maximum allowed one-shot timer delay (365 days in seconds).
const MAX_DURATION_SECONDS: u64 = 365 * 86_400;
/// Maximum prompt length, in characters, as the runner's tool counts it.
const MAX_PROMPT_CHARS: usize = 4_096;

pub(super) struct ValidatedTimer<'a> {
    pub(super) timer_type: TimerType,
    pub(super) fire_at: jiff::Timestamp,
    pub(super) cancel_condition: CancelCondition,
    pub(super) cancel_sender_id: Option<Uuid7>,
    pub(super) cron_expression: Option<&'a str>,
    pub(super) timezone: Option<&'a str>,
}

pub(super) fn validate_create<'a>(
    request: &'a TimerCreateRequest<'a>,
    timer_id: &Uuid7,
    now: jiff::Timestamp,
) -> Result<ValidatedTimer<'a>, Refusal> {
    let prompt = request.prompt.trim();
    if prompt.is_empty()
        || request.prompt.chars().count() > MAX_PROMPT_CHARS
        || request.prompt.contains('\0')
    {
        return Err(Refusal::malformed(DETAIL_PROMPT));
    }
    if request.max_iterations == Some(0) {
        return Err(Refusal::malformed(DETAIL_MAX_ITERATIONS));
    }
    match (request.duration_seconds, request.cron_expression.as_deref()) {
        (Some(seconds), None) => validate_one_shot(request, seconds, now),
        (None, Some(cron)) => validate_cron(request, timer_id, cron, now),
        _ => Err(Refusal::malformed(DETAIL_MODE)),
    }
}

fn validate_one_shot<'a>(
    request: &'a TimerCreateRequest<'a>,
    seconds: u64,
    now: jiff::Timestamp,
) -> Result<ValidatedTimer<'a>, Refusal> {
    if seconds == 0 || seconds > MAX_DURATION_SECONDS {
        return Err(Refusal::malformed(DETAIL_DURATION));
    }
    let condition = match request.timer_condition.unwrap_or_default() {
        TimerCancelCondition::Never => CancelCondition::Never,
        TimerCancelCondition::Any => CancelCondition::Any,
        TimerCancelCondition::Sender => CancelCondition::Sender,
    };
    let cancel_sender_id = match (condition, request.cancel_sender_id.as_deref()) {
        (CancelCondition::Sender, Some(raw)) => Some(parse_id(raw, DETAIL_SENDER_REQUIRED)?),
        (CancelCondition::Sender, None) => return Err(Refusal::malformed(DETAIL_SENDER_REQUIRED)),
        (_, Some(_)) => return Err(Refusal::malformed(DETAIL_SENDER_FORBIDDEN)),
        (_, None) => None,
    };
    let span = SignedDuration::from_secs(i64::try_from(seconds).unwrap_or(i64::MAX));
    let fire_at = now
        .checked_add(span)
        .map_err(|_overflow| Refusal::malformed(DETAIL_DURATION))?;
    Ok(ValidatedTimer {
        timer_type: TimerType::OneShot,
        fire_at,
        cancel_condition: condition,
        cancel_sender_id,
        cron_expression: None,
        timezone: None,
    })
}

pub(super) fn validate_cron<'a>(
    request: &'a TimerCreateRequest<'a>,
    timer_id: &Uuid7,
    cron: &'a str,
    now: jiff::Timestamp,
) -> Result<ValidatedTimer<'a>, Refusal> {
    if request
        .timer_condition
        .is_some_and(|cond| cond != TimerCancelCondition::Never)
    {
        return Err(Refusal::malformed(
            "cron timers do not support timer_condition other than never",
        ));
    }
    if request.cancel_sender_id.is_some() {
        return Err(Refusal::malformed(DETAIL_SENDER_FORBIDDEN));
    }
    let timezone = request.timezone.as_deref().unwrap_or(DEFAULT_TIMEZONE);
    checked(validate::Fields {
        expression: Some(cron),
        timezone: Some(timezone),
        message: Some(&request.prompt),
    })?;
    let fire_at = next_cron_fire(timer_id, 0, cron, timezone, now, request.exact_timing)
        .ok_or_else(|| Refusal::malformed(DETAIL_CRON_NEVER))?;
    Ok(ValidatedTimer {
        timer_type: TimerType::Cron,
        fire_at,
        cancel_condition: CancelCondition::Never,
        cancel_sender_id: None,
        cron_expression: Some(cron),
        timezone: Some(timezone),
    })
}

pub(super) fn summary_of(timer: Timer) -> TimerSummary<'static> {
    TimerSummary {
        timer_id: Cow::Owned(timer.schedule_id.unwrap_or(timer.id).into()),
        timer_type: Cow::Borrowed(timer.timer_type.as_str()),
        prompt: Cow::Owned(timer.prompt),
        fire_at: timer.fire_at,
        cancel_condition: match timer.cancel_condition {
            CancelCondition::Never => TimerCancelCondition::Never,
            CancelCondition::Any => TimerCancelCondition::Any,
            CancelCondition::Sender => TimerCancelCondition::Sender,
        },
        cancel_sender_id: timer.cancel_sender_id.map(|id| Cow::Owned(id.into())),
        cron_expression: timer.cron_expression.map(Cow::Owned),
        timezone: timer.timezone.map(Cow::Owned),
        exact_timing: timer.exact_timing,
        max_iterations: timer.max_iterations,
        fired_count: timer.fired_count,
        daemon: timer.daemon,
        created_at: timer.created_at,
    }
}
