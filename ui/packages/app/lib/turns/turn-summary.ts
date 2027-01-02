// Operator-readable text for a durable turn row.
//
// Every sentence produced here is derived from a field the row already carries.
// Nothing is invented: a turn with no recorded reply says so, an unmapped
// runner failure renders its own tag rather than a guess, and a payload shape
// this module does not recognise falls back to naming what arrived instead of
// rendering an empty row.
//
// Three surfaces read this module — the console thread, the console summary
// strip, and the turns table — so the vocabulary cannot drift between them.

import type { TurnDetail, TurnRow, TurnStatusValue } from "@/lib/api/turns";
import { EffortFallbackSchema } from "@/lib/api/turn-history-schema";
import { effortLabel } from "@/lib/api/workspace-models";
import { FLEET_ACTIVITY, fleetActivityText } from "./fleet-activity";
// Re-exported below so every consumer keeps importing this one module.
import {
  CONTINUATION_ACTOR_PREFIX, isGateContinuationActor, TASK_REPORT_PREFIX, taskReportHeadline,
  QUESTION_STATUS,
  turnHeadlineFrom,
  steerMessageFrom,
} from "./turn-payload";

// ── Actor vocabulary ──────────────────────────────────────────────────────
// Mirrors what the server writes: `steer:<user_id>` / `steer:api`
// (`steer_actor` / `ACTOR_MACHINE` in rustd/crates/daemon/afd_turns/src/steer/mod.rs),
// `webhook:<source>` (`actor` in
// rustd/crates/daemon/afd_api_ingress/src/handler/webhook/mod.rs), a platform identity
// such as `github-app` (`ACTOR_APP_GITHUB` in
// rustd/crates/daemon/afd_api_ingress/src/handler/webhook/github_app.rs), another
// fleet's steer, `fleet:<sender_fleet_id>` (`FLEET_ACTOR_PREFIX` in
// rustd/crates/daemon/afd_turns/src/steer/fleet.rs), and the runtime's own actors.

export const ACTOR = {
  STEER_PREFIX: "steer:",
  // The row a send paints before the daemon names its sender. Only a send
  // from this tab ever carries it.
  PENDING_STEER: "steer:pending",
  WEBHOOK_PREFIX: "webhook:",
  API_STEER: "steer:api",
  // Never the bare `fleet` below, which is this fleet's own reply.
  FLEET_STEER_PREFIX: "fleet:",
  FLEET: "fleet",
  CRON: "cron",
  CONTINUATION: "continuation",
  CONFIG_RELOAD: "config_reload",
  GATE_BLOCKED: "gate_blocked",
} as const;

export const TURN_STATUS = {
  RECEIVED: "received",
  PROCESSED: "processed",
  WAITING: "waiting",
  SLEEPING: "sleeping",
  RECORDED: FLEET_ACTIVITY.status,
  FLEET_ERROR: "fleet_error",
  GATE_BLOCKED: "gate_blocked",
  // A person stopped the turn (`PATCH …/turns/{turn_id}`); it gets no answer.
  CANCELLED: "cancelled",
} as const;

// A status the thread read and the admitted frame carry but no row stores: a
// message accepted and waiting for a runner (af_core::turn::status::QUEUED).
// Kept apart from TURN_STATUS, whose members are the stored vocabulary and
// the set a "latest run" is chosen from; a waiting message is not a run yet.
export const THREAD_STATUS = {
  QUEUED: "queued",
} as const;

// ── Sender labels ─────────────────────────────────────────────────────────
// The actor field carries an opaque account identifier for a steer, which no
// operator can read. The rendered sender is a word, never an identifier.

export const SENDER = {
  OPERATOR: "Operator",
  API: "API",
  GITHUB_APP: "GitHub App",
  ANOTHER_FLEET: "Another fleet",
  FLEET_FALLBACK: "Fleet",
  SCHEDULE: "Schedule",
  TIMER: "Timer",
  SUBAGENT: "Subagent",
  TASK_REPORT: "Task report",
  CONTINUATION: "Continuation",
  CONFIG_RELOAD: "Config reload",
  APPROVAL_GATE: "Approval gate",
  UNKNOWN: "System",
} as const;

export type MessageRole = "user" | "assistant" | "system";

/** Which side of the conversation an actor sits on. */
export function roleFor(actor: string): MessageRole {
  // A continuation carries the trigger it resumed; a resumed steer is still the
  // operator's turn.
  const base = baseActorOf(actor);
  // Another fleet's steer is a turn put to this fleet, as a person's is.
  if (base.startsWith(ACTOR.STEER_PREFIX) || base.startsWith(ACTOR.FLEET_STEER_PREFIX)) return "user";
  if (base === ACTOR.FLEET) return "assistant";
  return "system";
}

/** Whether `subject` sent this turn: their own steer, or a send from this tab
 * the daemon has not yet named. */
export function isSteerBy(actor: string, subject: string | null): boolean {
  if (actor === ACTOR.PENDING_STEER) return true;
  return subject !== null && actor === `${ACTOR.STEER_PREFIX}${subject}`;
}

// A source segment that is a bare opaque identifier — a Clerk user id, a Slack
// member id, a UUID — must never render. These reach the label through a
// `steer:<uid>` an exact match missed, a `continuation:steer:<uid>` chain, or a
// app actor like `slack:<member-id>`. The whole point of the sender label
// is that no operator sees an identifier (Invariant 2).
const OPAQUE_ID = /^(user_|sess_|org_)/i;

/** The actor a message speaks for: a continuation carries the one it resumed. */
export function baseActorOf(actor: string): string {
  return actor.startsWith(CONTINUATION_ACTOR_PREFIX) ? actor.slice(CONTINUATION_ACTOR_PREFIX.length) : actor;
}

/**
 * The name rendered beside a message. `fleetName` is the console's own fleet —
 * the design labels the fleet's messages with the fleet's name, not the word
 * "fleet". An actor this vocabulary does not recognise renders a readable slug
 * (`github-app`), never a raw account or member identifier.
 */
export function senderLabelFor(actor: string, fleetName?: string): string {
  // A continuation of a steer is still that operator speaking, not a new actor.
  const base = baseActorOf(actor);
  if (base === ACTOR.API_STEER) return SENDER.API;
  if (base.startsWith(ACTOR.STEER_PREFIX)) return SENDER.OPERATOR;
  if (base === ACTOR.FLEET) return fleetName && fleetName.length > 0 ? fleetName : SENDER.FLEET_FALLBACK;
  if (base.startsWith(ACTOR.WEBHOOK_PREFIX)) return sourceOf(base.slice(ACTOR.WEBHOOK_PREFIX.length));
  if (base.startsWith(TASK_REPORT_PREFIX)) return SENDER.TASK_REPORT;
  if (base === ACTOR.CRON || base.startsWith(`${ACTOR.CRON}:`)) return SENDER.SCHEDULE;
  if (base === ACTOR.CONTINUATION || isGateContinuationActor(actor)) return SENDER.CONTINUATION;
  if (base === ACTOR.CONFIG_RELOAD) return SENDER.CONFIG_RELOAD;
  if (base === ACTOR.GATE_BLOCKED) return SENDER.APPROVAL_GATE;
  // The message's first line names the sending fleet; the label names its kind.
  if (base.startsWith(ACTOR.FLEET_STEER_PREFIX)) return SENDER.ANOTHER_FLEET;
  // An app actor such as `slack:<member-id>`: name the source, drop the id.
  const colon = base.indexOf(":");
  if (colon > 0) return sourceOf(base.slice(0, colon));
  return sourceOf(base);
}

// A single source token: safe to render if it isn't an opaque identifier.
function sourceOf(token: string): string {
  const trimmed = token.trim();
  if (trimmed.length === 0 || OPAQUE_ID.test(trimmed)) return SENDER.UNKNOWN;
  if (trimmed === "github" || trimmed === "github-app") return SENDER.GITHUB_APP;
  if (trimmed === "timer") return SENDER.TIMER;
  if (trimmed === "subagent") return SENDER.SUBAGENT;
  if (trimmed === "slack") return "Slack";
  return trimmed;
}



// ── Runner failure vocabulary ─────────────────────────────────────────────
// The runner's FailureClass tags (rustd/crates/protocol/af_wire/src/report/mod.rs) in
// plain English. A tag this list has not caught up to renders its own name
// rather than throwing or hiding the failure.

export type TurnFailurePresentation = {
  label: string;
  guidance: "startup" | null;
};

const FAILURE_PRESENTATION: Record<string, TurnFailurePresentation> = {
  startup_posture: { label: "Failed a startup safety check", guidance: "startup" },
  policy_deny: { label: "Blocked by fleet policy", guidance: null },
  timeout_kill: { label: "Timed out", guidance: null },
  oom_kill: { label: "Ran out of memory", guidance: null },
  resource_kill: { label: "Hit a resource limit", guidance: null },
  runner_crash: { label: "The runner crashed", guidance: null },
  transport_loss: { label: "The response was interrupted", guidance: null },
  run_expired: { label: "The run expired", guidance: null },
  renewal_terminate: { label: "Stopped by run renewal policy", guidance: null },
  frame_too_large: { label: "Too large for a run to carry", guidance: null },
};

export function failurePresentationFor(tag: string): TurnFailurePresentation {
  return FAILURE_PRESENTATION[tag] ?? { label: tag, guidance: null };
}

export function failureSentenceFor(tag: string): string {
  return failurePresentationFor(tag).label;
}

// startup_posture is the runner refusing the run before the fleet starts; its
// cause says whether the fix is in the fleet's settings or on the runner.
export const RUNNER_REFUSAL_SENTENCE =
  "The runner refused this run before the fleet started.";

/**
 * The remediation line shown under a failure sentence. Only classes the
 * operator can actually act on from the console carry one — a guidance line
 * that cannot be followed is noise, so an unmapped or unactionable class
 * returns null and renders nothing.
 */
export const GUIDANCE = {
  STARTUP: `${RUNNER_REFUSAL_SENTENCE} If the cause names a fleet setting, change it and retry; if it names the runner or its host, retry once.`,
} as const;

export function guidanceFor(tag: string | null | undefined): string | null {
  if (!tag) return null;
  return failurePresentationFor(tag).guidance === "startup" ? GUIDANCE.STARTUP : null;
}

// ── Outcome sentences ─────────────────────────────────────────────────────

export const OUTCOME = {
  WORKING: "Still working.",
  WAITING_REPLY: `${QUESTION_STATUS.REQUESTED}.`,
  ANSWERED: `${QUESTION_STATUS.ANSWERED}.`,
  SLEEPING: "Sleeping until scheduled wake.",
  RECORDED: "Recorded.",
  WAITING_APPROVAL: "Waiting for approval.",
  FAILED: "The run failed.",
  // "Completed." and nothing more. This is reached for a processed row, and
  // the rows that reach it never carry the body: the page read is proven not
  // to select `response_text` (afd_turns history/statement/mod.rs asserts it), and
  // a completion frame carries the terminal row without it. A `null` here means
  // UNREAD, never "no reply", so no sentence may claim one was never recorded.
  // The one surface that holds the body — the turn detail dialog — says
  // absence from the body itself, with its own words.
  COMPLETED: "Completed.",
  // The turn's saved row answered 404 or 410: nothing is left to read the
  // answer from, so the row stops waiting and says so.
  REPLY_GONE: "The final reply is no longer available.",
  STOPPED: "Stopped.",
} as const;

const CAUSE_SEPARATOR = " — ";
const UNFINISHED_REPLY_SENTENCE = "This fleet couldn’t complete the reply.";

/**
 * What to say about a turn from the fields every read carries. Never empty —
 * this is the floor that guarantees no rendered row is blank. A failure with a recorded
 * cause line renders it after the plain-language sentence, so the operator
 * reads WHICH check failed, not only that one did.
 */
export function outcomeFor(
  row: Pick<TurnRow, "status" | "failure_label"> & Partial<Pick<TurnRow, "failure_detail">>,
): string {
  if (row.status === TURN_STATUS.RECEIVED || row.status === THREAD_STATUS.QUEUED) return OUTCOME.WORKING;
  if (row.failure_label) {
    // A runner failure may follow completed tool actions. The raw detail belongs
    // in diagnostics, not in a user-facing sentence or a blind retry prompt.
    if (row.failure_label === "runner_crash") return UNFINISHED_REPLY_SENTENCE;
    const detail = (row.failure_detail ?? "").trim();
    const sentence = failureSentenceFor(row.failure_label);
    // A detail that merely restates the sentence would read twice; only a
    // distinct cause earns the second clause.
    if (detail.length > 0 && detail !== sentence) return `${sentence}${CAUSE_SEPARATOR}${detail}`;
    return sentence;
  }
  if (row.status === TURN_STATUS.WAITING) return OUTCOME.WAITING_REPLY;
  if (row.status === TURN_STATUS.SLEEPING) return OUTCOME.SLEEPING;
  if (row.status === TURN_STATUS.RECORDED) return OUTCOME.RECORDED;
  if (row.status === TURN_STATUS.CANCELLED) return OUTCOME.STOPPED;
  if (row.status === TURN_STATUS.GATE_BLOCKED) return OUTCOME.WAITING_APPROVAL;
  if (row.status === TURN_STATUS.FLEET_ERROR) return OUTCOME.FAILED;
  return OUTCOME.COMPLETED;
}

/** Only the daemon knows which default this particular run used. */
export function effortNotice(raw: unknown): string | undefined {
  if (raw === undefined) return undefined;
  const fallback = EffortFallbackSchema.safeParse(raw).data;
  if (!fallback) return undefined;
  const level = fallback.default_level;
  return `${effortLabel[fallback.requested]} is unavailable. Used model default${level ? ` (${effortLabel[level]})` : ""}.`;
}

/** The same floor for a live frame, which carries a status but no durable row. */
export function outcomeForStatus(status: TurnStatusValue): string {
  return outcomeFor({ status, failure_label: null });
}

/**
 * The floor for a live completion frame, which may carry the failure cause the
 * durable row will hold — so the chat shows the real sentence without reload.
 * Empty strings mean "no cause" (the publisher's wire convention).
 */
export function outcomeForCompletion(
  status: TurnStatusValue,
  failureLabel: string | undefined,
  failureDetail: string | undefined,
): string {
  const label = (failureLabel ?? "").trim();
  return outcomeFor({
    status,
    failure_label: label.length > 0 ? label : null,
    failure_detail: failureDetail ?? null,
  });
}

/**
 * The trigger a durable row renders — the thing that WOKE the fleet, never the
 * fleet's answer. A durable turn row is one conversation turn: the actor and
 * `request_json` name the trigger (an operator's steer, a webhook, a cron),
 * and `response_text` carries the fleet's reply written back onto the SAME row
 * (`UPDATE_FLEET_EVENT_RESULT` in rustd/crates/daemon/afd_turns/src/sql.rs UPDATEs
 * response_text WHERE turn_id). So the trigger body
 * comes only from the actor + request payload; the reply is `replyBodyFor`.
 *
 * An assistant-actor row has no separate trigger (it IS a reply); returns "".
 */
export function triggerBodyFor(row: Pick<TurnDetail, "actor" | "request_json" | "event_type">): string {
  if (row.event_type === FLEET_ACTIVITY.type) return fleetActivityText(row.request_json);
  const role = roleFor(row.actor);
  if (role === "user") return steerMessageFrom(row.request_json);
  if (role === "assistant") return "";
  return taskReportHeadline(row.actor, row.request_json) ?? turnHeadlineFrom(row.request_json, row.event_type);
}

/**
 * The fleet's reply on a durable row — the text UPDATEd into `response_text`
 * after the trigger's turn completes. Empty until the fleet answers; the row
 * conversion falls back to `outcomeFor` so a reply-less turn still says what
 * happened rather than rendering blank.
 */
export function replyBodyFor(row: Pick<TurnDetail, "response_text">): string {
  // An initial tab or four spaces can start an indented Markdown block.
  const text = row.response_text ?? "";
  return text.trim() ? text : "";
}

// The payload vocabulary is part of this module's public surface — split for
// file length only. Importing from `turn-payload` directly is equally valid;
// these keep every existing call site working unchanged.
export {
  turnHeadlineFrom,
  turnLinkFrom,
  turnReferenceFrom,
  HEADLINE,
  QUESTION_STATUS,
  parsePayload,
  steerMessageFrom,
} from "./turn-payload";
