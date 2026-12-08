import { ScheduleSchema } from "@/lib/api/schedule-types";
import { TOOL_NAME } from "./tool-call-shape";
import type { ToolResult } from "../../replies/fleetReplyMessage";
import { TOOL_CALL_STATUS } from "@/lib/streaming/fleet-stream-tool-trace";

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

/** A successful request can return a schedule still awaiting registration or removal. */
export function scheduleReceipt(name: string, outcome: ToolResult | undefined) {
  if (name !== TOOL_NAME.SCHEDULE && name !== TOOL_NAME.CRON_ADD && name !== TOOL_NAME.CRON_UPDATE && name !== TOOL_NAME.CRON_REMOVE) return;
  if (outcome?.status !== TOOL_CALL_STATUS.SUCCEEDED || outcome.outputTail !== undefined || !outcome.outputHead?.startsWith("{")) return;
  try {
    const result = ScheduleSchema.safeParse(JSON.parse(outcome.outputHead));
    return result.success ? {...result.data, raw: outcome.outputHead} : undefined;
  } catch {return undefined;}
}
