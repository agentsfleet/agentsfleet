import type { ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import { mayBeClipped, stringArg } from "./tool-call-text";
import { z } from "zod";

import { TOOL_NAME } from "./tool-call-shape";

const STATE = z.enum(["running", "done", "failed", "interrupted", "closed"]);
const ID = z.int().positive();
const START = z.object({agent_id: ID});
const WAIT = z.discriminatedUnion("status", [
  z.object({status: z.literal("running")}),
  z.object({status: z.literal("done"), answer: z.string()}),
  z.object({status: z.literal("failed"), detail: z.string()}),
  z.object({status: z.literal("interrupted")}),
  z.object({status: z.literal("closed")}),
]);
const LIST = z.array(z.object({agent_id: ID, status: STATE}));
const INPUT = z.object({accepted: z.boolean()});
const STOP = z.object({previous_status: STATE});

export type SubagentState = z.infer<typeof STATE>;

export const SUBAGENT_STATE_LABEL = {
  running: "Running", done: "Done", failed: "Failed", interrupted: "Interrupted", closed: "Closed",
} as const satisfies Record<SubagentState, string>;

type AgentReceipt =
  | {kind: "start"; value: z.infer<typeof START>}
  | {kind: "wait"; value: z.infer<typeof WAIT>; shortened?: true}
  | {kind: "list"; value: z.infer<typeof LIST>}
  | {kind: "input"; value: z.infer<typeof INPUT>}
  | {kind: "stop"; value: z.infer<typeof STOP>};

const RECEIPT_KIND = new Map<string, AgentReceipt["kind"]>([
  [TOOL_NAME.SPAWN_AGENT, "start"], [TOOL_NAME.WAIT_AGENT, "wait"], [TOOL_NAME.LIST_AGENTS, "list"],
  [TOOL_NAME.SEND_INPUT, "input"], [TOOL_NAME.FOLLOWUP_TASK, "input"],
  [TOOL_NAME.CLOSE_AGENT, "stop"], [TOOL_NAME.INTERRUPT_AGENT, "stop"],
]);

export function isSubagentTool(name: string): boolean {
  return RECEIPT_KIND.has(name);
}

export function subagentTarget(value: unknown): number | undefined {
  const parsed = ID.safeParse(value);
  return parsed.success ? parsed.data : undefined;
}

/** The tool trace keeps bounded output edges. A clipped wait can retain its complete leading status field and matching end. */
export function readSubagentReceipt(name: string, output: string | undefined, tail?: string): AgentReceipt | undefined {
  const kind = RECEIPT_KIND.get(name);
  if (kind === undefined || output === undefined) return undefined;
  let value: unknown;
  try { value = JSON.parse(output); } catch {
    if (kind !== "wait" || !tail?.endsWith('"}')) return undefined;
    if (output.startsWith('{"status":"done","answer":"')) return {kind, shortened: true, value: {status: "done", answer: "The recorded answer was shortened."}};
    if (output.startsWith('{"status":"failed","detail":"')) return {kind, shortened: true, value: {status: "failed", detail: "The recorded error detail was shortened."}};
    return undefined;
  }
  switch (kind) {
    case "start": return receipt(kind, START, value);
    case "wait": return receipt(kind, WAIT, value);
    case "list": return receipt(kind, LIST, value);
    case "input": return receipt(kind, INPUT, value);
    case "stop": return receipt(kind, STOP, value);
  }
}

export function subagentReport(result: z.infer<typeof WAIT>): string | undefined {
  return result.status === "done" ? result.answer : result.status === "failed" ? result.detail : undefined;
}

function receipt<Kind extends AgentReceipt["kind"], Schema extends z.ZodType>(kind: Kind, schema: Schema, value: unknown) {
  const parsed = schema.safeParse(value);
  return parsed.success ? {kind, value: parsed.data} : undefined;
}

export type ProgressAgent = {id: number; state: SubagentState; assignment?: string; report?: string; assignmentCallId?: string; reportCallId?: string};

export function recordAgent(agents: Map<number, ProgressAgent>, name: string, args: ToolArgs, output: string | undefined, tail?: string, callId?: string) {
  const receipt = readSubagentReceipt(name, output, tail);
  if (receipt === undefined) return;
  if (receipt.kind === "list") {
    for (const agent of receipt.value) updateAgent(agents, agent.agent_id, agent.status);
    return;
  }
  const id = receipt.kind === "start" ? receipt.value.agent_id : subagentTarget(args.target);
  if (id === undefined) return;
  if (receipt.kind === "start" || (receipt.kind === "input" && name === TOOL_NAME.FOLLOWUP_TASK && receipt.value.accepted)) {
    const message = stringArg(args, "message");
    agents.set(id, {id, state: "running", ...(message ? {assignment: message} : {}),
      ...(message && mayBeClipped(message) && callId ? {assignmentCallId: callId} : {})});
  }
  if (receipt.kind === "wait") {
    const state = receipt.value;
    const report = subagentReport(state);
    updateAgent(agents, id, state.status, report, receipt.shortened ? callId : undefined);
  }
  if (receipt.kind === "stop" && name === TOOL_NAME.CLOSE_AGENT && receipt.value.previous_status !== "running") {
    updateAgent(agents, id, "closed");
  }
}

function updateAgent(agents: Map<number, ProgressAgent>, id: number, state: SubagentState, report?: string, reportCallId?: string) {
  const previous = agents.get(id);
  const retained = previous?.state === state || state === "closed" ? previous?.report : undefined;
  const text = report ?? retained;
  const source = report === undefined && retained !== undefined ? previous?.reportCallId : reportCallId;
  agents.set(id, {id, state, ...(previous?.assignment ? {assignment: previous.assignment} : {}),
    ...(previous?.assignmentCallId ? {assignmentCallId: previous.assignmentCallId} : {}),
    ...(text === undefined ? {} : {report: text}), ...(source ? {reportCallId: source} : {})});
}
