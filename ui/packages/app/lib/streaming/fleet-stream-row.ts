import type { TurnUpload } from "@/lib/api/message-files";
import { readDurableTaskActivityHistory, type DurableTaskActivityHistory } from "../task-activity";
import type { TurnDetail, TurnRow } from "@/lib/api/turns";
import type { ContextProgress } from "../context-progress";
import { DurableTaskId } from "@/lib/api/tasks";
import { readNanos } from "@/lib/api/nanos";
import { FLEET_ACTIVITY } from "@/lib/turns/fleet-activity";
import { gateLinks, type GateLinks } from "@/lib/turns/turn-gate-state";
import {
  TURN_STATUS,
  THREAD_STATUS,
  effortNotice,
  outcomeFor,
  replyBodyFor,
  roleFor,
  triggerBodyFor,
} from "@/lib/turns/turn-summary";
import { readSavedTrace, type ToolArgs, type ToolOutcome } from "./fleet-stream-tool-trace";
import type { FleetProcessCard, FleetSubagentCard } from "./fleet-stream-lifecycle";

// The row model the live timeline is made of, the one conversion from a
// durable row into it, and the two readers every wire value passes through.
// Split from the frame reducers so the reducers, the merge and the fleet
// facts can all build on it without importing one another: the model is the
// bottom of the streaming vocabulary.

/** A figure off the wire, or null for anything that is not a number. SSE
 * payloads are untrusted; a missing or malformed figure renders as unknown,
 * never as a fabricated zero. */
export function figure(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

/** A frame's message as a row's text, marked when the frame says it is only
 * the message's head. The wire is untrusted: anything but `true` is whole. */
export function frameMessage(message: unknown, trimmed: unknown): Pick<FleetTurn, "text" | "textTrimmed"> {
  const value = text(message);
  return trimmed === true && value.length > 0 ? { text: value, textTrimmed: true } : { text: value };
}

/** A string off the wire, trimmed, or empty for anything that is not one — so
 * a malformed field renders as absent instead of throwing inside the
 * EventSource listener and losing the frame. */
export function text(value: unknown): string {
  return typeof value === "string" ? value.trim() : "";
}

// The server's durable statuses plus the one the browser owns: a submission
// awaiting its server identifier. A refused submission leaves the timeline.
export const AGENTSFLEET_TURN_STATUS = {
  RECEIVED: TURN_STATUS.RECEIVED,
  PROCESSED: TURN_STATUS.PROCESSED,
  AGENT_ERROR: TURN_STATUS.FLEET_ERROR,
  GATE_BLOCKED: TURN_STATUS.GATE_BLOCKED,
  WAITING: TURN_STATUS.WAITING,
  SLEEPING: TURN_STATUS.SLEEPING,
  CANCELLED: TURN_STATUS.CANCELLED,
  QUEUED: THREAD_STATUS.QUEUED,
  RECORDED: TURN_STATUS.RECORDED,
  OPTIMISTIC: "optimistic",
  // A send the fleet's live run took at its next model call. Its own turn is
  // answered when that run reports, with the run's reply.
  FOLDED: "folded",
} as const;

/** What a folded send shows until the run it joined answers it. */
export const FOLDED_OUTCOME = "Sent to the active run";

export type FleetTurnStatus =
  (typeof AGENTSFLEET_TURN_STATUS)[keyof typeof AGENTSFLEET_TURN_STATUS];

// The statuses a turn ends in. Only these are final: `received` and `queued`
// are still moving, and a page that read them can trail what the stream has
// already shown.
export const TERMINAL_STATUSES: ReadonlySet<string> = new Set([
  AGENTSFLEET_TURN_STATUS.PROCESSED,
  AGENTSFLEET_TURN_STATUS.AGENT_ERROR,
  AGENTSFLEET_TURN_STATUS.GATE_BLOCKED,
  AGENTSFLEET_TURN_STATUS.WAITING,
  AGENTSFLEET_TURN_STATUS.SLEEPING,
  AGENTSFLEET_TURN_STATUS.CANCELLED,
  AGENTSFLEET_TURN_STATUS.RECORDED,
]);

// One tool the fleet called while working a turn, as the three tool frames
// describe it — started with no timing yet, progressing with elapsed time,
// completed with the final wall time and its outcome — or as the turn's saved
// trace records it.
export type FleetToolCall = ToolOutcome & {
  name: string;
  /** The runner's id for this call, when its frames carry one. */
  callId?: string;
  /** Browser clock at this call's first frame; the wire carries no start instant. */
  startedAtMs: number;
  /** Wall time so far (from a progress frame) or final (from a completion). */
  ms: number | null;
  done: boolean;
  /** The redacted arguments, absent when the call named none. */
  args?: ToolArgs;
  /** Closed as interrupted only because its turn ended first. The runner's
   * activity is best-effort and its report may overtake it, so a completion
   * that lands later, or the saved trace, still replaces this guess. */
  closedAtSettle?: true;
};

export type FleetTurn = GateLinks & {
  id: string;
  role: "user" | "assistant" | "system";
  actor: string;
  /**
   * The trigger body — what woke the fleet (an operator's steer, a webhook
   * headline). Fixed at creation from the actor + request payload; the fleet's
   * reply never overwrites it. Empty for a row that is itself a reply.
   */
  text: string;
  /** `text` is a live frame's head of a longer message: the saved row holds
   * the whole of it, and a read of that row replaces `text` and drops this. */
  textTrimmed?: true;
  /**
   * The fleet's reply on this same durable row (`response_text`), accumulated
   * from CHUNK frames while streaming. Empty until the fleet answers; the row
   * then renders `outcome` in the reply's place.
   */
  reply: string;
  /** The merged terminal row supplied its answer, request and trace together. */
  savedReply?: boolean;
  /** Incremental reasoning, kept apart from the answer and tool protocol. */
  reasoning?: string;
  thinking?: boolean;
  /** Browser clock at the first reasoning text, and when the answer, the
   * completion or a recovery ended it. On the row, not the chip, so a chat
   * that remounts mid-thought resumes the same clock. */
  reasoningStartedAtMs?: number;
  reasoningEndedAtMs?: number;
  /** The streamed draft awaits the durable final turn detail. */
  replyRecovering?: boolean;
  /** A replacement attempt has started; its final saved reply remains authoritative. */
  runRestarted?: true;
  /** Identifies the observed restart so a polite notice is spoken once per attempt. */
  restartAttempt?: string;
  contextProgress?: ContextProgress;
  durableTaskActivity?: DurableTaskActivityHistory;
  durableTaskId?: string | null;
  durableTaskTitle?: string | null;
  contextProgressHidden?: true;
  /**
   * What the reply bubble says when `reply` is empty — the honest floor that
   * keeps a completed turn from rendering blank. Recomputed on status change.
   */
  outcome: string;
  /**
   * The runner's failure class for a failed turn (`startup_posture`, …), kept
   * beside the rendered `outcome` sentence because remediation guidance is
   * chosen by the CLASS, not by the sentence. Null on a clean or in-flight
   * turn — a row that has not failed has no class to carry.
   */
  failureLabel: string | null;
  /**
   * The recorded cause line for a failed turn, kept beside the class so a
   * summary above the thread can name WHICH check failed without re-parsing
   * it back out of the rendered outcome sentence.
   */
  failureDetail: string | null;
  effortNotice?: string;
  createdAt: Date;
  status: FleetTurnStatus;
  /** Kept through reconnection until a turn update arrives. */
  awaitingActivity?: true;
  /** This session observed admission or receipt on the live stream. */
  observedStart?: "queued" | "received";
  /** True while this locally submitted row still carries the browser clock.
   * The first server timestamp clears it so backfill can order the turn. */
  clientTimestamp?: boolean;
  /** Monotonic browser clock at local submission, for first visible paint.
   * Only a row this tab sent carries it, so it is also how the thread tells
   * its own run from the same operator's in another tab (`reportsOwnRun`). */
  submittedAtMs?: number;
  /** The actor the daemon will name this tab's send under (`steer:<user>`),
   * on its optimistic row, when the sender is known: what a turn announced
   * before the 202 is checked against (`HeldTurns`). */
  sentAs?: string;
  uploads?: readonly TurnUpload[];
  artifacts?: TurnDetail["artifacts"];
  /**
   * The run's figures, as the daemon reported them: tokens spent, wall time,
   * and the summed telemetry cost. Absent on a row the browser assembled from
   * an opening frame or a chunk — the run has not reported — and null where
   * the daemon reported none; the strip renders both as unknown, never zero.
   */
  tokens?: number | null;
  wallMs?: number | null;
  costNanos?: string | null;
  /** Tools called while working this turn, in first-seen order. */
  tools?: FleetToolCall[];
  /** Cross-turn asynchronous subagents observed on this turn, deduplicated by childLaneId. */
  subagents?: FleetSubagentCard[];
  /** Background guest processes observed on this turn, deduplicated by processId. */
  processes?: FleetProcessCard[];
  /** Calls the saved trace dropped to stay inside its bounds. */
  omittedCallCount?: number;
  custom?: { requestJson?: string | null };
};

/** Ends an open reasoning span once; a span never opened stays unopened. */
export function closeReasoningSpan(turn: FleetTurn, nowMs: number): FleetTurn {
  return turn.reasoningStartedAtMs === undefined || turn.reasoningEndedAtMs !== undefined
    ? turn
    : { ...turn, reasoningEndedAtMs: nowMs };
}

/// The payload stand-in for a turn whose body is not on hand — a live frame
/// carries none, and a list row no longer does either.
export const EMPTY_PAYLOAD = "{}";

// A durable row becomes a rendered turn: the trigger (from the actor + request
// payload) and the fleet's reply (from response_text on the same row). Neither
// clobbers the other, so an operator's own message survives reload and the
// fleet's answer is never dropped or attributed to the operator.
export function rowToTurn(row: TurnRow | TurnDetail): FleetTurn {
  // Thread pages include bodies. Turns list pages include only the header.
  const bodies = row as Partial<TurnDetail>;
  const request_json = bodies.request_json ?? EMPTY_PAYLOAD;
  const reply = replyBodyFor({response_text: bodies.response_text ?? null});
  // A list row carries no trace, and a run that recorded none carries null:
  // either way the row says nothing about its calls.
  const trace = readSavedTrace(bodies.tool_calls, Date.parse(row.created_at));
  return {
    uploads: bodies.uploads,
    artifacts: bodies.artifacts,
    id: row.turn_id,
    role: roleFor(row.actor),
    actor: row.actor,
    text: triggerBodyFor({ actor: row.actor, event_type: row.event_type, request_json }),
    reply,
    savedReply: TERMINAL_STATUSES.has(row.status) && !!reply && carriesBody(request_json) && (bodies.tool_calls === null || trace !== null),
    outcome: row.status === TURN_STATUS.RECORDED && row.event_type === FLEET_ACTIVITY.type ? "" : outcomeFor(row),
    failureLabel: row.failure_label ?? null,
    failureDetail: row.failure_detail ?? null,
    effortNotice: effortNotice(row.effort_fallback),
    createdAt: new Date(row.created_at),
    status: row.status as FleetTurnStatus,
    tokens: figure(row.tokens),
    wallMs: figure(row.wall_ms),
    costNanos: readNanos(row.cost_nanos),
    custom: { requestJson: request_json },
    durableTaskActivity: readDurableTaskActivityHistory(bodies.durable_task_activity),
    ...turnTask(row),
    ...gateLinks(row),
    ...(trace === null ? {} : { tools: trace.calls, omittedCallCount: trace.omitted }),
  };
}

/** History, backfill and inline completions carry the same pair. Never reuse a title across IDs. */
export function turnTask(row: Pick<TurnRow, "durable_task_id" | "durable_task_title">, prior?: FleetTurn) {
  const id = row.durable_task_id && DurableTaskId.safeParse(row.durable_task_id).data;
  if (!id) return {};
  const title = text(row.durable_task_title) || (prior?.durableTaskId === id ? prior.durableTaskTitle : undefined);
  return {durableTaskId: id, durableTaskTitle: title};
}

/** A row holding no trigger body — opened by a frame, or rebuilt from a list
 * row, neither of which carries one — takes it from a served row that does.
 * A turn's body is written once, with the turn, so the served copy is the one
 * to show. Live frames can also omit the task identity and files. */
export function withServedTrigger(turn: FleetTurn, row: TurnRow | TurnDetail | undefined): FleetTurn {
  if (row) {
    const {questionKey, answerToKey} = gateLinks(row);
    if (questionKey !== turn.questionKey || answerToKey !== turn.answerToKey) turn = {...turn, questionKey, answerToKey};
  }
  if (row?.durable_task_id) {
    const task = turnTask(row, turn);
    if (task.durableTaskId && (turn.durableTaskId !== task.durableTaskId || turn.durableTaskTitle !== task.durableTaskTitle)) {
      turn = {...turn, ...task};
    }
  }
  if (row && "uploads" in row && row.uploads && !sameUploads(row.uploads, turn.uploads)) turn = {...turn, uploads: row.uploads};
  const body = row && "request_json" in row ? row.request_json : undefined;
  if (row === undefined || !carriesBody(body) || carriesBody(turn.custom?.requestJson)) return turn;
  const filled: FleetTurn = {...turn, text: triggerBodyFor({actor: row.actor, event_type: row.event_type, request_json: body}), custom: {requestJson: body}};
  // The served body is whole: a frame's mark that it held only the head goes.
  delete filled.textTrimmed;
  return filled;
}

export function carriesBody(json: string | null | undefined): json is string {
  return typeof json === "string" && json !== EMPTY_PAYLOAD;
}

/** Whether two rows render alike: every field equal, `createdAt` by its
 * instant and `custom` by the payload it carries. */
export function sameTurn(a: FleetTurn, b: FleetTurn): boolean {
  const keys = new Set([...Object.keys(a), ...Object.keys(b)] as (keyof FleetTurn)[]);
  return [...keys].every((key) => a[key] === b[key]
    || (key === "createdAt" && a.createdAt.getTime() === b.createdAt.getTime())
    || (key === "uploads" && sameUploads(a.uploads, b.uploads))
    || (key === "custom" && a.custom?.requestJson === b.custom?.requestJson));
}

function sameUploads(a?: readonly TurnUpload[], b?: readonly TurnUpload[]): boolean {
  return !!a && !!b && a.length === b.length && a.every((upload, index) => {
    const other = b[index];
    return other?.id === upload.id && other.name === upload.name
      && other.media_type === upload.media_type && other.size_bytes === upload.size_bytes;
  });
}
