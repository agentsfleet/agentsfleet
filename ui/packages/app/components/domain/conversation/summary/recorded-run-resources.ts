import { isPreviewCommand } from "@/lib/streaming/fleet-preview-command";
import type { FleetTurn, FleetToolCall } from "@/lib/streaming/fleet-stream-row";
import { AGENTSFLEET_TURN_STATUS } from "@/lib/streaming/fleet-stream-row";
import { TOOL_CALL_STATUS } from "@/lib/streaming/fleet-stream-tool-trace";
import { TOOL_NAME } from "../../activity/tools/presentation/tool-call-shape";
import { parseAbsoluteUrl } from "@/components/domain/activity/tools/presentation/tool-call-text";
import { keptText } from "../../activity/tools/presentation/kept-output";
import { printedLines, processStatus, sessionReceipt } from "@/components/domain/activity/tools/presentation/tool-receipts";

import { recordAgent, type ProgressAgent, isSubagentTool, SUBAGENT_STATE_LABEL } from "../../activity/tools/presentation/subagent-receipt";

type ResourceState = "Closed" | "Running" | "Last seen running" | "Done" | "Failed" | "Interrupted";
export type RunResource = {key: string; kind: "agent" | "process"; label: string; state: ResourceState; detail: string; subagent?: {turnId: string; agent: ProgressAgent}};
type RunResources = {rows: RunResource[]; previews: string[]};
const CHILD_STATES = new Map<string, ResourceState>([["done", "Done"], ["failed", "Failed"], ["interrupted", "Interrupted"]]);
const EMPTY: RunResources = {rows: [], previews: []};
const cache = new WeakMap<FleetTurn, RunResources>();

/** Child and terminal session identifiers belong to the run that created them. */
export function recordedRunResources(turn: FleetTurn): RunResources {
  const known = cache.get(turn);
  if (known) return known;
  if (!turn.tools?.length) return EMPTY;
  const rows = new Map<string, RunResource>();
  const running = turn.status === AGENTSFLEET_TURN_STATUS.RECEIVED ? "Running" : "Last seen running";
  const agents = new Map<number, ProgressAgent>();
  const previews = new Set<string>();
  for (const tool of turn.tools) {
    if (tool.status === TOOL_CALL_STATUS.SUCCEEDED && isSubagentTool(tool.name)) {
      recordAgent(agents, tool.name, tool.args ?? {}, tool.outputHead ?? tool.outputTail, tool.outputTail, tool.callId);
    }
    const row = observeRunTool(tool, turn.id, running, rows);
    if (row?.kind === "process" && row.label === "Preview server") {
      // A background server may first print its URL in a subsequent poll.
      for (const href of previewLinks(printed(tool), turn.reply)) previews.add(href);
    }
  }
  for (const agent of agents.values()) {
    const key = turn.id + ":agent:" + agent.id;
    const label = rows.get(key)?.label ?? "Subagent " + agent.id;
    rows.set(key, {key, kind: "agent", label, state: agent.state === "running" ? running : SUBAGENT_STATE_LABEL[agent.state],
      subagent: {turnId: turn.id, agent}, detail: [agent.assignment, agent.report].filter(Boolean).join("\n\n")});
  }
  // A command that ends by itself says so in an event, never in a tool answer.
  for (const {processId, status, exitCode} of turn.processes ?? []) {
    const row = rows.get(turn.id + ":process:" + processId);
    if (row) record(rows, {...row, state: endedState(status, exitCode) ?? row.state});
  }
  const result = rows.size ? {rows: [...rows.values()], previews: [...previews]} : EMPTY;
  cache.set(turn, result);
  return result;
}

export function observeRunTool(tool: FleetToolCall, turnId: string, running: "Running" | "Last seen running", rows: Map<string, RunResource>): RunResource | undefined {
  const {name, args} = tool;
  if (name === TOOL_NAME.MANAGE_PROCESS && (tool.status === TOOL_CALL_STATUS.SUCCEEDED || tool.status === TOOL_CALL_STATUS.FAILED)) {
    if (typeof args?.process_id !== "number") return;
    const row = rows.get(turnId + ":process:" + args.process_id);
    if (!row) return;
    const killed = args.action === "kill" && tool.status === TOOL_CALL_STATUS.SUCCEEDED;
    return record(rows, {...row, state: endedState(killed ? "killed" : processStatus(tool)?.status, tool.exitCode) ?? row.state});
  }
  if (tool.status !== TOOL_CALL_STATUS.SUCCEEDED) return;
  if (name === TOOL_NAME.SPAWN || name === "wait_agent" || name === "interrupt_agent") {
    const output = objectOutput(tool.outputHead) ?? clippedChildState(tool);
    if (!output) return;
    const id = name === TOOL_NAME.SPAWN ? output.child_id : args?.child_id;
    if (typeof id !== "number" || !Number.isSafeInteger(id) || id < 0) return;
    const key = turnId + ":agent:" + id;
    if (name === TOOL_NAME.SPAWN) {
      const task = typeof args?.task === "string" ? args.task.trim() : "";
      return record(rows, {key, kind: "agent", label: task || "Agent " + id, state: running, detail: task});
    } else {
      const row = rows.get(key);
      const state = typeof output.status === "string" && (output.status === "running" ? running : CHILD_STATES.get(output.status));
      if (row && state) {
        const detail = typeof output.answer === "string" ? output.answer : typeof output.detail === "string" ? output.detail : row.detail;
        return record(rows, {...row, state, detail});
      }
    }
  } else if (name === TOOL_NAME.RUN_COMMAND) {
    return observeProcess(tool, turnId, running, rows);
  }
}

/** How a command ended, by the runner's own word for it, or nothing while it runs. */
function endedState(status: string | undefined, exitCode: number | undefined): ResourceState | undefined {
  if (status === "running") return undefined;
  if (status === "killed") return "Closed";
  if (status === "migrated") return "Interrupted";
  if (exitCode !== undefined) return exitCode === 0 ? "Done" : "Failed";
  // A command cut off before it could exit has no code.
  return status === "exited" ? "Interrupted" : undefined;
}

function record(rows: Map<string, RunResource>, row: RunResource): RunResource {
  rows.set(row.key, row);
  return row;
}

function objectOutput(text?: string): Record<string, unknown> | null {
  if (!text) return null;
  try {
    const value: unknown = JSON.parse(text);
    return typeof value === "object" && value !== null && !Array.isArray(value) ? value as Record<string, unknown> : null;
  } catch { return null; }
}

// The native State struct serializes its status first, followed by its answer or detail.
// A long JSON string is split into two wire edges. Recover only that complete status field.
function clippedChildState(tool: FleetToolCall): Record<string, unknown> | null {
  if (tool.name !== "wait_agent" || !tool.outputTail?.endsWith('"}')) return null;
  const head = tool.outputHead ?? "";
  if (head.startsWith('{"status":"done","answer":"')) return {status: "done", detail: "The recorded answer was shortened."};
  if (head.startsWith('{"status":"failed","detail":"')) return {status: "failed", detail: "The recorded error detail was shortened."};
  return null;
}

function observeProcess(tool: FleetToolCall, turnId: string, running: ResourceState, rows: Map<string, RunResource>) {
  const session = sessionReceipt(tool);
  if (session && typeof tool.args?.command_line === "string") {
    const command = tool.args.command_line;
    const key = turnId + ":process:" + session.id;
    const label = isPreviewCommand(command) ? "Preview server" : command.split("\n")[0] || "Command";
    return record(rows, {key, kind: "process", label, state: running, detail: [command, keptText(session.output)].filter(Boolean).join("\n")});
  }
}

/** What the server itself printed. A status also quotes the command line, which proves no address, so a clipped one says nothing here. */
function printed({name, outputHead, outputTail}: FleetToolCall): string {
  return name === TOOL_NAME.MANAGE_PROCESS ? printedLines(name, outputHead) ?? "" : [outputHead, outputTail].join("\n");
}

function previewLinks(detail: string, reply: string): string[] {
  const links: string[] = [];
  const reported = new Set(detail.split(/\s+/));
  for (const match of reply.matchAll(/(?<=\[(?:launch|open|view) preview\]\()https?:\/\/[^\s()<>]+(?=\))/gi)) {
    const href = match[0];
    if (!reported.has(href)) continue;
    const url = parseAbsoluteUrl(href);
    // A runner-local address would point at the reader’s own machine.
    if (url && !url.username && !url.password && !/(?:^|\.)localhost\.?$|^127\.|^0\.0\.0\.0$|^\[::1?\]$/i.test(url.hostname)) links.push(url.href);
  }
  return links;
}
