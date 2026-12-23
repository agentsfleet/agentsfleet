import { z } from "zod";
import { Instant } from "@/lib/api/decode";
import { TOOL_NAME } from "./tool-call-shape";
import type { ToolResult } from "../../replies/fleetReplyMessage";
import { TOOL_CALL_STATUS } from "@/lib/streaming/fleet-stream-tool-trace";

// What the daemon answers a new timer or recurring schedule with (`af_wire::schedule_verb::TimerCreated`).
const TimerCreatedSchema = z.object({timer_id: z.string(), fire_at: Instant});
// Guffbolt's process output ends with this line when a session was returned.
const OPEN_SESSION = /(?:^|\n)Process running with session ID (\d+)\r?\n?$/;
const HTTP_STATUS = /^(?:\[upstream_status\] )?Status: ([1-5]\d{2})(?: [^\r\n]*)?\r?\n/;

function sessionEvidence(outcome: ToolResult | undefined): {id: string; edge: string} | undefined {
  if (outcome?.status !== TOOL_CALL_STATUS.SUCCEEDED || outcome.exitCode !== undefined) return undefined;
  const edge = outcome.outputTail ?? outcome.outputHead;
  if (edge === undefined) return undefined;
  const id = OPEN_SESSION.exec(edge)?.[1];
  return id === undefined ? undefined : {id, edge};
}

export function recordedSessionId(outcome: ToolResult | undefined): string | undefined {
  return sessionEvidence(outcome)?.id;
}

export function sessionReceipt(outcome: ToolResult | undefined): {id: string; output: ToolResult} | undefined {
  if (outcome === undefined) return undefined;
  const session = sessionEvidence(outcome);
  if (session === undefined) return undefined;
  const {id, edge} = session;
  return {id, output: withoutReceipt(outcome, outcome.outputTail === undefined
    ? {outputHead: edge.replace(OPEN_SESSION, "")}
    : {outputTail: edge.replace(OPEN_SESSION, "")})};
}

export function httpReceipt(outcome: ToolResult | undefined): {status: string; output: ToolResult} | undefined {
  const head = outcome?.outputHead ?? "";
  const match = HTTP_STATUS.exec(head);
  const status = match?.[1];
  if (outcome === undefined || status === undefined) return undefined;
  return {status: `HTTP ${status}`, output: withoutReceipt(outcome, {outputHead: head.replace(HTTP_STATUS, "")})};
}

function withoutReceipt(outcome: ToolResult, edge: Partial<ToolResult>): ToolResult {
  const count = outcome.outputLineCount;
  return {...outcome, ...edge, outputLineCount: count === undefined ? count : Math.max(0, count - 1)};
}

/** When a schedule the call set first fires. A list, a cancel and a clipped answer stay as recorded. */
export function scheduleReceipt(name: string, outcome: ToolResult | undefined): {fireAt: string; raw: string} | undefined {
  if (name !== TOOL_NAME.SCHEDULE) return undefined;
  if (outcome?.status !== TOOL_CALL_STATUS.SUCCEEDED || outcome.outputTail !== undefined || !outcome.outputHead?.startsWith("{")) return undefined;
  try {
    const result = TimerCreatedSchema.safeParse(JSON.parse(outcome.outputHead));
    return result.success ? {fireAt: result.data.fire_at, raw: outcome.outputHead} : undefined;
  } catch {return undefined;}
}
