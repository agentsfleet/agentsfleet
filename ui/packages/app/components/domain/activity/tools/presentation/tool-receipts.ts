import { z } from "zod";
import { Instant } from "@/lib/api/decode";
import { TOOL_NAME } from "./tool-call-shape";
import { CLIP_MARK, isClipped } from "./tool-call-text";
import type { ToolResult } from "../../replies/fleetReplyMessage";
import { TOOL_CALL_STATUS } from "@/lib/streaming/fleet-stream-tool-trace";

// What a receipt reads of a call, live or saved.
type Recorded = Pick<ToolResult, "status" | "exitCode" | "outputHead" | "outputTail" | "outputLineCount">;

// What the daemon answers a new timer or recurring schedule with (`af_wire::schedule_verb::TimerCreated`).
const TimerCreatedSchema = z.object({timer_id: z.string(), fire_at: Instant});
// `run_command` ends its answer with this line when it leaves the command running.
const OPEN_SESSION = /(?:^|\n)Process running in background with process_id (\d+)(?: \(daemon=true\))?\. [^\r\n]*$/;
// `manage_process` answers a status with one JSON object, these fields first.
const PROCESS_STATUS = /^\{"process_id":(\d+),"status":"([a-z_]+)"/;
const StatusSchema = z.object({process_id: z.number(), output_tail: z.string()});
const HTTP_STATUS = /^(?:\[upstream_status\] )?Status: ([1-5]\d{2})(?: [^\r\n]*)?\r?\n/;

function sessionEvidence(outcome: Recorded | undefined): {id: string; line: string; before: string} | undefined {
  if (outcome?.status !== TOOL_CALL_STATUS.SUCCEEDED || outcome.exitCode !== undefined) return undefined;
  const edge = outcome.outputTail ?? outcome.outputHead ?? "";
  const [line, id] = OPEN_SESSION.exec(edge) ?? [];
  return line === undefined || id === undefined ? undefined : {id, line, before: edge.slice(0, -line.length)};
}

export function recordedSessionId(outcome: ToolResult | undefined): string | undefined {
  return sessionEvidence(outcome)?.id;
}

export function sessionReceipt<T extends Recorded>(outcome: T | undefined): {id: string; output: T} | undefined {
  const session = sessionEvidence(outcome);
  if (outcome === undefined || session === undefined) return undefined;
  const {id, line, before} = session;
  return {id, output: withoutReceipt(outcome, outcome.outputTail === undefined
    ? {outputHead: before}
    : {outputHead: withoutCutLine(outcome.outputHead ?? "", line), outputTail: before})};
}

/** The head of a clipped answer can end partway into the line its tail holds whole. */
function withoutCutLine(head: string, line: string): string {
  const last = head.lastIndexOf("\n");
  const cut = isClipped(head) ? -CLIP_MARK.length : undefined;
  return last >= 0 && line.startsWith(head.slice(last, cut)) ? head.slice(0, last) : head;
}

/** Which process a `manage_process` status speaks of, and what it says. */
export function processStatus(outcome: Recorded | undefined): {id: string; status: string} | undefined {
  const [, id, status] = PROCESS_STATUS.exec(outcome?.outputHead ?? "") ?? [];
  return id === undefined || status === undefined ? undefined : {id, status};
}

/** The lines a process printed, out of the status that quotes them. A clipped status is no longer whole, and stays as recorded. */
export function printedLines(name: string, answer: string | undefined): string | undefined {
  if (name !== TOOL_NAME.MANAGE_PROCESS || answer === undefined) return undefined;
  try {
    return StatusSchema.parse(JSON.parse(answer)).output_tail;
  } catch {return undefined;}
}

/** `outcome` as its reader sees it: a whole status gives way to the lines it quotes. */
export function withPrintedLines(name: string, outcome: ToolResult | undefined): ToolResult | undefined {
  const lines = printedLines(name, outcome?.outputHead);
  return lines === undefined ? outcome : {...outcome, outputHead: lines, outputLineCount: undefined};
}

export function httpReceipt(outcome: ToolResult | undefined): {status: string; output: ToolResult} | undefined {
  const head = outcome?.outputHead ?? "";
  const match = HTTP_STATUS.exec(head);
  const status = match?.[1];
  if (outcome === undefined || status === undefined) return undefined;
  return {status: `HTTP ${status}`, output: withoutReceipt(outcome, {outputHead: head.replace(HTTP_STATUS, "")})};
}

function withoutReceipt<T extends Recorded>(outcome: T, edge: Partial<Recorded>): T {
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
