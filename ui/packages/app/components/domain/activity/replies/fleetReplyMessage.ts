import type { ThreadMessageLike } from "@assistant-ui/react";
import * as v from "valibot";

import { activityTracePart, recordedActivityTrace } from "./fleet-activity-trace";
import { isSteerBy } from "@/lib/turns/turn-summary";
import { TOOL_NAME } from "../tools/presentation/tool-call-shape";
import {
  AGENTSFLEET_TURN_STATUS,
  type FleetTurn,
  type FleetToolCall,
} from "@/lib/streaming/fleet-stream-row";
import {
  FILE_CHANGES,
  WEB_SOURCES,
  TOOL_CALL_STATUS,
  TOOL_CALL_STATUS_SCHEMA,
  type ToolArgs,
} from "@/lib/streaming/fleet-stream-tool-trace";

// A reply row as assistant-ui models it: an assistant message whose status is
// the run's, and whose content is the reasoning, tool-call and text parts the
// library groups, times and renders. Pure — a row and its converted base in,
// one message out.

/** Custom-bag keys for the reasoning span; the library has no field for it. */
export const REASONING_SPAN = {
  STARTED: "reasoningStartedAtMs",
  ENDED: "reasoningEndedAtMs",
} as const;

/** Custom-bag keys for turn duration and the calls it did not record. On
 * the reply, never the trigger: the trigger's conversion is compared to detect
 * a changed row, and a turn's figures change while its trigger does not. */
export const REPLY_FIGURE = {
  WALL_MS: "replyWallMs",
  OMITTED_CALLS: "omittedCallCount",
} as const;

// A done call's `result`: what tells the library the call finished, and what
// its cell shows. Each field narrows on its own, as the frames that fill it do.
const TOOL_RESULT = v.object({
  status: v.fallback(v.optional(TOOL_CALL_STATUS_SCHEMA), undefined),
  outputHead: v.fallback(v.optional(v.string()), undefined),
  outputTail: v.fallback(v.optional(v.string()), undefined),
  outputLineCount: v.fallback(v.optional(v.number()), undefined),
  exitCode: v.fallback(v.optional(v.number()), undefined),
  callId: v.fallback(v.optional(v.string()), undefined),
  changes: FILE_CHANGES,
  sources: WEB_SOURCES,
});

export type ToolResult = v.InferOutput<typeof TOOL_RESULT>;

/** The status type assistant-ui gives a message or part that is still running. */
export const STATUS_RUNNING = "running";
const RUNNING = { type: STATUS_RUNNING } as const;
// A finished turn stopped normally; the message status needs the reason, a
// part's status does not.
const MESSAGE_COMPLETE = { type: "complete", reason: "stop" } as const;
const PART_COMPLETE = { type: "complete" } as const;
const IN_FLIGHT: ReadonlySet<string> = new Set([
  AGENTSFLEET_TURN_STATUS.OPTIMISTIC,
  AGENTSFLEET_TURN_STATUS.QUEUED,
  AGENTSFLEET_TURN_STATUS.RECEIVED,
]);
const TOOL_CALL_ID_INFIX = ":tool:";
const ERROR_STATUSES: ReadonlySet<string> = new Set([TOOL_CALL_STATUS.FAILED, TOOL_CALL_STATUS.INTERRUPTED]);
const INTERNAL_MEMORY_TOOLS: ReadonlySet<string> = new Set([
  TOOL_NAME.MEMORY_RECALL, TOOL_NAME.MEMORY_STORE, TOOL_NAME.MEMORY_LIST, TOOL_NAME.MEMORY_FORGET,
]);

type ReplyPart = Exclude<ThreadMessageLike["content"], string>[number];

/** Whether this turn's reply is still running: the rule behind a reply
 * row's status. */
export function isReplyInFlight(turn: FleetTurn): boolean {
  return IN_FLIGHT.has(turn.status);
}

/** Whether the thread reports a run: the newest turn is one this tab sent,
 * and its reply is still running. The viewport's top anchor pins a running
 * turn to the top wherever the reader is, so a turn a teammate, the API, a
 * webhook, or the same operator in another tab sent never engages it, and a
 * reader back in the history stays where they are. */
export function reportsOwnRun(turns: readonly FleetTurn[], subject: string | null): boolean {
  const newest = turns.at(-1);
  if (newest === undefined || !isReplyInFlight(newest) || !isSteerBy(newest.actor, subject)) return false;
  // A row this tab painted keeps its submit clock through every frame, and
  // another tab's row never had one. A turn announced before its 202 waits in
  // the stream (`HeldTurns`) until the 202 says whose it is.
  return newest.submittedAtMs !== undefined;
}

/**
 * Re-shape a converted row as its reply. `base` carries the row's custom bag
 * (status, outcome, failure, timing), so the reply reads the same fields the
 * trigger does.
 */
export function toReplyMessage(base: ThreadMessageLike, turn: FleetTurn, requestActor = turn.actor): ThreadMessageLike {
  return {
    ...base,
    role: "assistant",
    status: isReplyInFlight(turn) ? RUNNING : MESSAGE_COMPLETE,
    content: replyParts(turn),
    metadata: {
      ...base.metadata,
      custom: {
        ...base.metadata?.custom,
        artifacts: turn.artifacts,
        requestActor,
        sharedMemoryDenied: turn.status === AGENTSFLEET_TURN_STATUS.PROCESSED && turn.tools?.some(tool =>
          INTERNAL_MEMORY_TOOLS.has(tool.name) && tool.status === TOOL_CALL_STATUS.FAILED &&
          tool.outputHead?.startsWith("[shared_memory_not_granted]")),
        awaitingActivity: turn.awaitingActivity,
        observedStart: turn.observedStart,
        durableTaskActivity: turn.durableTaskActivity,
        durableTaskId: turn.durableTaskId,
        durableTaskTitle: turn.durableTaskTitle,
        durableTaskState: turn.durableTaskState,
        contextProgress: turn.contextProgressHidden ? undefined : turn.contextProgress,
        [REASONING_SPAN.STARTED]: turn.reasoningStartedAtMs,
        [REASONING_SPAN.ENDED]: turn.reasoningEndedAtMs,
        [REPLY_FIGURE.WALL_MS]: turn.wallMs,
        [REPLY_FIGURE.OMITTED_CALLS]: turn.omittedCallCount,
      },
    },
  };
}

/** Reasoning, then each tool call in first-seen order, then the answer. */
export function replyParts(turn: FleetTurn): ReplyPart[] {
  const parts: ReplyPart[] = [];
  const reasoning = turn.reasoning ?? "";
  if (reasoning.length > 0) {
    // The part's own status: the thought stops running when the answer
    // starts, while the message keeps running until the turn ends.
    parts.push({ type: "reasoning", text: reasoning, status: turn.thinking === true ? RUNNING : PART_COMPLETE });
  }
  const activity = recordedActivityTrace(turn);
  if (activity.length) parts.push(activityTracePart(activity));
  // Keep the recorded trace intact; internal memory bookkeeping has no chat row.
  (turn.tools ?? []).forEach((tool, index) => {
    if (!INTERNAL_MEMORY_TOOLS.has(tool.name)) parts.push(toolCallPart(turn.id, tool, index));
  });
  const answer = turn.reply.trim();
  if (answer.length > 0) parts.push({ type: "text", text: answer });
  return parts;
}

/** A tool-call part's result, or undefined while the call runs. */
export function readToolResult(result: unknown): ToolResult | undefined {
  if (result === undefined) return undefined;
  const parsed = v.safeParse(TOOL_RESULT, result);
  return parsed.success ? parsed.output : {};
}

type PartFields = { result: ToolResult | undefined; timing: { startedAt: number; completedAt?: number } };

// A call's result and timing, by the call object they describe. The reducer
// keeps a call's object until the call itself changes, so a reply converted
// again for a streamed word hands each cell the same objects and its memo
// holds; a WeakMap lets a replaced call's entry go with it.
const PART_FIELDS = new WeakMap<FleetToolCall, PartFields>();

// What a call that named no arguments was made with. One object for all of
// them: left off, the library mints a fresh `{}` for the part each time the
// reply is converted, and a fresh object breaks every memo that holds it.
const NO_ARGS: ToolArgs = Object.freeze({});

function toolCallPart(turnId: string, tool: FleetToolCall, index: number): ReplyPart {
  const { result, timing } = partFields(tool);
  return {
    type: "tool-call",
    // The runner's own id when it names the call: a saved trace that replaces
    // the live list keeps each call's identity even where positions differ.
    toolCallId: `${turnId}${TOOL_CALL_ID_INFIX}${tool.callId ?? index}`,
    toolName: tool.name,
    args: tool.args ?? NO_ARGS,
    ...(result === undefined ? {} : { result, isError: tool.status !== undefined && ERROR_STATUSES.has(tool.status) }),
    timing,
  };
}

function partFields(tool: FleetToolCall): PartFields {
  const known = PART_FIELDS.get(tool);
  if (known !== undefined) return known;
  const completedAt = tool.done && tool.ms !== null ? tool.startedAtMs + tool.ms : undefined;
  const fields: PartFields = {
    result: tool.done ? toolResult(tool) : undefined,
    timing: completedAt === undefined ? { startedAt: tool.startedAtMs } : { startedAt: tool.startedAtMs, completedAt },
  };
  PART_FIELDS.set(tool, fields);
  return fields;
}

function toolResult({ status, outputHead, outputTail, outputLineCount, exitCode, callId, changes, sources }: FleetToolCall): ToolResult {
  return { status, outputHead, outputTail, outputLineCount, exitCode, callId, changes: changes === undefined ? undefined : [...changes], sources: sources && [...sources] };
}
