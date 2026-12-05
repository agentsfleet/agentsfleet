import type { ToolResult } from "../../replies/fleetReplyMessage";
import { TOOL_CALL_STATUS } from "@/lib/streaming/fleet-stream-tool-trace";

// Guffbolt's process output ends with this line when a session was returned.
const OPEN_SESSION = /(?:^|\n)Process running with session ID (\d+)\r?\n?$/;
const HTTP_STATUS = /^(?:\[upstream_status\] )?Status: ([1-5]\d{2})(?: [^\r\n]*)?\r?\n/;

export function recordedSessionId(outcome: ToolResult | undefined): string | undefined {
  if (outcome?.status !== TOOL_CALL_STATUS.SUCCEEDED || outcome.exitCode !== undefined) return undefined;
  return OPEN_SESSION.exec(outcome.outputTail ?? outcome.outputHead ?? "")?.[1];
}

export function sessionReceipt(outcome: ToolResult | undefined): {id: string; output: ToolResult} | undefined {
  const id = recordedSessionId(outcome);
  if (outcome === undefined || id === undefined) return undefined;
  const edge = outcome.outputTail ?? outcome.outputHead ?? "";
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
