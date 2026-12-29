import type { MessageState } from "@assistant-ui/react";
import type { ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import type { CellState } from "../copy/tool-call-copy";
import { readToolResult, type ToolResult } from "../../replies/fleetReplyMessage";
import { formatElapsed } from "@/lib/turns/run-figures-format";
import { CELL_STATE, cellState, toolCopy } from "../copy/tool-call-copy";
import { ARGS_NOT_RECORDED, TOOL_NAME } from "./tool-call-shape";
import { pathArg, stringArg, urlArg } from "./tool-call-text";
import { processStatus, recordedSessionId } from "./tool-receipts";
import { AGENTSFLEET_TURN_STATUS as TURN } from "@/lib/streaming/fleet-stream-row";
import { isCommand, makesGood } from "./tool-recovery";
import { mcpLabel } from "./mcp-label";
import { CATALOG_ACTIVITY, type ActivityKind } from "./tool-catalog-activity";

type Description = {running: string; done: string; target: string; kind: ActivityKind};
export type ToolActivity = {label: string; target: string; kind: ActivityKind; state: CellState; note?: string; sessionOpen?: boolean};
const KNOWN: ReadonlySet<string> = new Set(Object.values(TOOL_NAME));
// The finished coordination turn uses the work disclosure; its steps name the actual calls.
const COORDINATION: ReadonlySet<string> = new Set([TOOL_NAME.FLEET_STEER, TOOL_NAME.FLEET_ACTIVITY]);
const PREFIX = {[CELL_STATE.FAILED]: "Failed", [CELL_STATE.INTERRUPTED]: "Interrupted", [CELL_STATE.SETTLED]: "Outcome unavailable",
  [CELL_STATE.RECOVERED]: "Tried", [CELL_STATE.ATTENTION]: "Needs attention"};
const PRIORITY: Record<CellState, number> = {running: 4, failed: 3, attention: 2, interrupted: 2, settled: 1, recovered: 0, succeeded: 0};

/** Activity reads bounded input fields; expanded details own diff and output parsing. */
export function toolActivity(name: string, args: ToolArgs | undefined, state: CellState): ToolActivity {
  const description = describe(name, args);
  const label = state === CELL_STATE.SUCCEEDED ? description.done : state === CELL_STATE.RUNNING ? description.running
    : `${PREFIX[state]}: ${description.running.toLowerCase()}`;
  return {label, target: description.target, kind: description.kind, state};
}

/** Targets and raw tool names belong in the disclosure. */
export function toolActivityLabel(activity: ToolActivity, expanded = false): string {
  if (expanded && activity.kind === "approved-access") return "Confirmed access";
  const label = activity.label;
  if (activity.kind === "write" && !/\bfiles?\b/.test(label)) return `${label} file`;
  if (activity.kind === "tool" && /\b(using|used)$/i.test(label)) return `${label} ${expanded ? activity.target : "tool"}`;
  return label;
}

/** A synchronous shell returns its outcome; run_command can return while a process is still running. */
export function recordedToolState(name: string, outcome: ToolResult | undefined, running: boolean): CellState {
  const state = cellState(outcome !== undefined, outcome?.status, running);
  if (state === CELL_STATE.INTERRUPTED || (!isCommand(name) && name !== TOOL_NAME.MANAGE_PROCESS)) return state;
  if (outcome?.exitCode !== undefined) return outcome.exitCode === 0 ? state : CELL_STATE.FAILED;
  // Only a status speaks of the process. A kill, an input or a list did what it was asked.
  const unsaid = name === TOOL_NAME.MANAGE_PROCESS ? processStatus(outcome) !== undefined : name !== TOOL_NAME.SHELL;
  return state === CELL_STATE.SUCCEEDED && unsaid ? CELL_STATE.SETTLED : state;
}

/** Interpret the tool's own receipt separately from the action it attempted. */
export function receiptActivity(name: string, args: ToolArgs | undefined, state: CellState, outcome: ToolResult | undefined): ToolActivity {
  const activity = toolActivity(name, args, state);
  // A command that ran keeps its exit; a call that never took effect must not read as done.
  if (state === CELL_STATE.RECOVERED || state === CELL_STATE.ATTENTION) {
    const note = receiptNote(outcome, state === CELL_STATE.RECOVERED);
    const label = isCommand(name) && outcome?.exitCode !== undefined ? "Ran command"
      : name === TOOL_NAME.MANAGE_PROCESS && outcome?.status === CELL_STATE.SUCCEEDED ? describe(name, args).done
      : "Tried " + describe(name, args).running.toLowerCase();
    return {...activity, label, note};
  }
  if (name === TOOL_NAME.FLEET_STEER && state === CELL_STATE.SUCCEEDED) {
    if (args?.intent === "acknowledgment") return {...activity, label: "Acknowledged without waking fleet"};
    if (outcome?.outputHead?.startsWith("No new information.")) return {...activity, label: "Skipped repeated exchange"};
    if (outcome?.outputHead?.startsWith("Delivered to fleet ")) return {...activity, label: "Sent fleet message"};
  }
  if (name === TOOL_NAME.REQUEST_ACCESS && outcome?.status === CELL_STATE.SUCCEEDED && typeof args?.name === "string"
    && outcome.outputHead === `${args.name} is already available to this fleet, and this run holds it.`) {
    return {...activity, kind: "approved-access", label: "Access already available"};
  }
  if (name === TOOL_NAME.RUN_COMMAND && state === CELL_STATE.SETTLED && recordedSessionId(outcome) !== undefined)
    return {...activity, label: "Started command", sessionOpen: true};
  if (name === TOOL_NAME.MANAGE_PROCESS && outcome?.status === CELL_STATE.SUCCEEDED)
    return {...toolActivity(name, args, CELL_STATE.SUCCEEDED), state};
  return activity;
}

export type GroupActivity = ToolActivity & {recoveredCalls?: ReadonlySet<string>};

// Only recognized diagnostics can appear outside the raw output panel.
function receiptNote(outcome: ToolResult | undefined, recovered: boolean) {
  const head = outcome?.outputHead ?? "";
  if (head.includes("shared_memory_not_granted")) return "Shared memory access not granted";
  if (outcome?.exitCode) return "Exit " + outcome.exitCode + (recovered ? " (recovered)" : "");
  const http = /^(?:\[upstream_status\] )?(?:HTTP|Status:)\s*([45]\d\d)\b/i.exec(head);
  if (http) return "HTTP " + http[1];
  if (/file not found|no such file|\bENOENT\b/i.test(head)) return "File not found";
  if (/invalid (parameter|argument)/i.test(head)) return "Invalid parameter";
  return recovered ? "Recovered" : "Needs attention";
}

export type ToolOverrides = ReadonlyMap<string, typeof CELL_STATE.RECOVERED | typeof CELL_STATE.ATTENTION>;

/** Classify once across all groups. Keep the runner's raw result intact for the drawer. */
export function turnToolStates(content: MessageState["content"], status: string, running: boolean): ToolOverrides {
  const later = new Set<string>();
  const states = new Map<string, "recovered" | "attention">();
  for (let i = content.length - 1; i >= 0; i--) {
    const part = content[i];
    if (part?.type !== "tool-call") continue;
    const result = readToolResult(part.result);
    const state = recordedToolState(part.toolName, result, !result);
    if (state === CELL_STATE.SUCCEEDED) later.add(part.toolName);
    if (state !== CELL_STATE.FAILED) continue;
    const memoryDenied = result?.outputHead?.includes("shared_memory_not_granted");
    if (!memoryDenied && (status === TURN.PROCESSED || later.has(part.toolName))) {
      states.set(part.toolCallId, CELL_STATE.RECOVERED);
    } else if (!running && (memoryDenied || status !== TURN.AGENT_ERROR)) {
      states.set(part.toolCallId, CELL_STATE.ATTENTION);
    }
  }
  return states;
}

/** Whole-turn evidence takes precedence over local probes and equivalent jobs. */
export function toolGroupActivity(content: MessageState["content"], indices: readonly number[], running: boolean,
  wallMs?: number | null, failedCallId?: string | null, overrides?: ToolOverrides): GroupActivity {
  const calls = indices.flatMap(index => {const part = content[index]; return part?.type === "tool-call" ? [part] : [];});
  const receipts = calls.map(call => {
    const result = readToolResult(call.result);
    const state = overrides?.get(call.toolCallId) ?? recordedToolState(call.toolName, result, running && call.result === undefined);
    return {call, result, state};
  });
  const lastSuccess = receipts.findLastIndex(receipt => receipt.state === CELL_STATE.SUCCEEDED);
  // A group that ends on a failure recovered nothing.
  const canRecover = receipts.at(-1)?.state !== CELL_STATE.FAILED;
  // A successful non-shell step cannot clear a group in which every command failed.
  const lastSuccessfulCommand = receipts.findLastIndex(({call, state}) => isCommand(call.toolName) && state === CELL_STATE.SUCCEEDED);
  const madeGood = (index: number) => {
    const failed = receipts[index];
    return failed !== undefined && receipts.slice(index + 1).some(({call, state}) => state === CELL_STATE.SUCCEEDED && makesGood(failed.call, call));
  };
  const recoveredCalls = new Set<string>();
  let state: CellState = CELL_STATE.SUCCEEDED;
  let lastActive: (typeof calls)[number] | undefined;
  let activeCount = 0;
  let firstFailure: (typeof calls)[number] | undefined;
  let firstProbe: (typeof calls)[number] | undefined;
  let failures = 0;
  let commands = 0;
  for (const [index, {call, result, state: current}] of receipts.entries()) {
    if (isCommand(call.toolName)) commands++;
    const exited = isCommand(call.toolName) && !!result?.exitCode;
    if (current === CELL_STATE.RECOVERED) {
      recoveredCalls.add(call.toolCallId);
      continue;
    }
    if (current === CELL_STATE.FAILED && canRecover && call.toolCallId !== failedCallId &&
        (exited ? index < lastSuccessfulCommand : madeGood(index))) {
      recoveredCalls.add(call.toolCallId);
      continue;
    }
    if (current === CELL_STATE.RUNNING) {lastActive = call; activeCount++; continue;}
    if (current === CELL_STATE.FAILED) {
      // A tool error explains a settled failure better than an earlier command exit.
      if (exited) firstProbe ??= call;
      else firstFailure ??= call;
      failures++;
    }
    if (PRIORITY[current] > PRIORITY[state]) state = current;
  }
  firstFailure ??= firstProbe;
  const recovery = recoveredCalls.size ? {recoveredCalls} : {};
  if (lastActive) {
    const active = toolActivity(lastActive.toolName, lastActive.args, CELL_STATE.RUNNING);
    const target = activeCount === 1 ? active.target : [active.target, `${activeCount} active`].filter(Boolean).join(" · ");
    return {...active, target, ...recovery};
  }
  // The tool failed, but the fleet can still act on that result while the turn is open.
  if (running && state === CELL_STATE.FAILED) return {label: "Tool results", target: "", state: CELL_STATE.SETTLED, kind: "tool", ...recovery};
  const tools = calls.length - commands;
  const counts = [tools ? `${tools} ${tools === 1 ? "tool" : "tools"}` : "", commands ? `${commands} ${commands === 1 ? "command" : "commands"}` : ""].filter(Boolean).join(", ");
  if (!running && failedCallId !== undefined) {
    const failed = receipts.filter(({call, result}) => recordedToolState(call.toolName, result, false) === CELL_STATE.FAILED);
    const cause = failed.find(({call}) => call.toolCallId === failedCallId);
    if (cause) {
      const activity = toolActivity(cause.call.toolName, cause.call.args, CELL_STATE.FAILED);
      return {...activity, label: `${toolActivityLabel(activity)} · ${counts}`, target: ""};
    }
    if (failed.length) return {label: `${counts} · ${failed.length} didn’t work`, target: "", state: CELL_STATE.SETTLED, kind: "tool", ...recovery};
  }
  if (state === CELL_STATE.ATTENTION) return {label: "Needs attention", target: "", state, kind: "tool", ...recovery};
  if (recoveredCalls.size && !firstFailure && state !== CELL_STATE.INTERRUPTED) {
    const count = calls.length + (calls.length === 1 ? " step" : " steps");
    return {label: workLabel(wallMs) + " · " + count, state: CELL_STATE.SUCCEEDED, target: "", kind: "tool", ...recovery};
  }
  const single = calls[0];
  if (calls.length === 1 && single && state === CELL_STATE.SUCCEEDED) {
    const label = mcpLabel(single.toolName);
    if (label) return {label, target: "", state, kind: "tool"};
  }
  if (calls.length === 1 && single && (state !== CELL_STATE.SUCCEEDED || (KNOWN.has(single.toolName) && !COORDINATION.has(single.toolName)))) {
    return receiptActivity(single.toolName, single.args, state, readToolResult(single.result));
  }
  if (state === CELL_STATE.SUCCEEDED && calls.length === 2
    && calls[0]?.toolName === TOOL_NAME.WEB_SEARCH && calls[1]?.toolName === TOOL_NAME.WEB_FETCH) {
    return {label: "Searched the web and read a page", target: "", kind: "request", state};
  }
  if (firstFailure) {
    // Mixed results describe the work recorded here. The turn reports its own outcome separately.
    if (lastSuccess >= 0) return {label: `Tool results · ${counts}`, target: "", state: CELL_STATE.SETTLED, kind: "tool", ...recovery};
    const label = tools === 0 ? `${failures} of ${commands} commands failed` : `${failureSummary(firstFailure, failures)} · ${counts}`;
    return {label, target: "", state, kind: "tool", ...recovery};
  }
  const worked = workLabel(wallMs);
  const outcome = state === CELL_STATE.SUCCEEDED ? worked : state === CELL_STATE.INTERRUPTED ? "Interrupted" : "Outcome unavailable";
  return {label: counts ? `${outcome} · ${counts}` : "Tool activity", target: "",
    state: calls.length === 0 ? CELL_STATE.SETTLED : state,
    kind: "tool", ...recovery};
}

function workLabel(wallMs?: number | null) {
  return wallMs != null && Number.isFinite(wallMs) && wallMs >= 0 ? "Worked for " + formatElapsed(wallMs) : "Worked";
}

// Only the action belongs in the heading. Never promote a command line, target or output.
function failureSummary(call: {toolName: string; args: ToolArgs}, failures: number) {
  const action = isCommand(call.toolName) ? "Command failed" : toolActivityLabel(toolActivity(call.toolName, call.args, CELL_STATE.FAILED));
  return failures === 1 ? action : `${action} · ${failures - 1} more ${failures === 2 ? "failure" : "failures"}`;
}

function describe(name: string, args: ToolArgs | undefined): Description {
  const entry = CATALOG_ACTIVITY.get(name);
  if (entry) return {running: entry[0], done: entry[1], kind: entry[2], target: catalogTarget(name, args)};
  const target = args === undefined ? ARGS_NOT_RECORDED : pathArg(args);
  switch (name) {
    case TOOL_NAME.FILE_READ:
      return {running: "Reading file", done: "Read file", target, kind: "read"};
    case TOOL_NAME.FILE_WRITE: case TOOL_NAME.FILE_EDIT:
      return {...toolCopy(name, undefined).verbs, target, kind: "write"};
    case TOOL_NAME.APPLY_PATCH: return {running: "Editing files", done: "Edited files", target: "", kind: "write"};
    case TOOL_NAME.RUN_COMMAND: case TOOL_NAME.SHELL:
      return {running: "Running command", done: "Ran command", kind: "command",
        target: first(stringArg(args, name === TOOL_NAME.SHELL ? "command" : "command_line"))};
    case TOOL_NAME.HTTP_REQUEST: return request(args);
    case TOOL_NAME.WEB_SEARCH: case TOOL_NAME.WEB_FETCH: {
      const copy = toolCopy(name, args);
      return {...copy.verbs, target: copy.target, kind: name === TOOL_NAME.WEB_SEARCH ? "request" : "read"};
    }
    case TOOL_NAME.MEMORY_LIST:
      return {running: "Listing memories", done: "Listed memories", target: "", kind: "list"};
    case TOOL_NAME.MEMORY_RECALL: return {running: "Recalling memory", done: "Recalled memory", target: first(stringArg(args, "query")), kind: "read"};
    case TOOL_NAME.MEMORY_STORE: return {running: "Saving memory", done: "Saved memory", target: first(stringArg(args, "key")), kind: "tool"};
    case TOOL_NAME.MEMORY_FORGET: return {running: "Forgetting memory", done: "Forgot memory", target: first(stringArg(args, "key")), kind: "tool"};
    case TOOL_NAME.FLEET_ACTIVITY: return {running: "Reading fleet activity", done: "Read fleet activity", target: "", kind: "read"};
    case TOOL_NAME.FLEET_STEER:
      return {running: "Handling fleet message", done: "Handled fleet message", target: "", kind: "tool"};
    case TOOL_NAME.SCHEDULE: {
      // One tool sets, lists and cancels, so without its arguments nothing says which it did.
      if (args === undefined) return {running: "Using schedule", done: "Used schedule", target: ARGS_NOT_RECORDED, kind: "schedule"};
      const copy = toolCopy(name, args);
      return {...copy.verbs, target: copy.target, kind: "schedule"};
    }
    case TOOL_NAME.MANAGE_PROCESS: return manageProcess(args);
    case TOOL_NAME.UPDATE_PLAN: {
      const steps = args?.plan;
      return {...toolCopy(name, undefined).verbs, target: Array.isArray(steps) ? `${steps.length} ${steps.length === 1 ? "step" : "steps"}` : "", kind: "task"};
    }
    case TOOL_NAME.BROWSER: {
      const copy = toolCopy(name, args);
      return {...copy.verbs, target: copy.target, kind: "read"};
    }
    case TOOL_NAME.GIT: return git(args);
    case TOOL_NAME.PROPOSE_CHANGE: return {running: "Validating and publishing changes", done: "Published tested changes", target: "", kind: "pull-request"};
    default: {
      if (!KNOWN.has(name)) return {running: "Using", done: "Used", target: name, kind: "tool"};
      return {...toolCopy(name, undefined).verbs, target: name, kind: "tool"};
    }
  }
}

function manageProcess(args: ToolArgs | undefined): Description {
  const action = stringArg(args, "action");
  const [running, done] = action === "send_input" ? ["Sending input to background job", "Sent input to background job"]
    : action === "kill" ? ["Stopping background job", "Stopped background job"]
    : action === "list" ? ["Listing background jobs", "Listed background jobs"]
    : ["Checking background job", "Checked background job"];
  return {running, done, target: "", kind: "command"};
}

function catalogTarget(name: string, args: ToolArgs | undefined): string {
  switch (name) {
    case TOOL_NAME.LIST_MCP_RESOURCES: case TOOL_NAME.LIST_MCP_RESOURCE_TEMPLATES:
      return first(stringArg(args, "server"));
    case TOOL_NAME.REQUEST_ACCESS: return first(stringArg(args, "name"));
    case TOOL_NAME.TASK_START: return first(stringArg(args, "title"));
    case TOOL_NAME.IMAGE: case TOOL_NAME.LS: return pathArg(args);
    case TOOL_NAME.FIND: case TOOL_NAME.GREP:
      return [first(stringArg(args, "pattern")), pathArg(args) || first(stringArg(args, "glob"))].filter(Boolean).join(" · ");
    case TOOL_NAME.TOOL_SEARCH: return first(stringArg(args, "query"));
    case TOOL_NAME.ASK_USER: return first(stringArg(args, "question"));
    default: return "";
  }
}

function request(args: ToolArgs | undefined): Description {
  const method = stringArg(args, "method") ?? "GET";
  const raw = stringArg(args, "url");
  const named = urlArg(raw ?? "");
  if (named === null) return {running: "Making request", done: "Made request", target: raw === undefined ? ARGS_NOT_RECORDED : "", kind: "request"};
  const {url, page} = named;
  const pathname = page.slice(url.origin.length);
  if (url.protocol !== "https:" && url.protocol !== "http:") return {running: "Making request", done: "Made request", target: "", kind: "request"};
  const target = `${method} ${page}`;
  if (method === "GET" && ["/healthz", "/readyz"].includes(pathname))
    return {running: "Checking environment", done: "Checked environment", target: url.origin, kind: "check"};
  if (method === "GET" && /^\/v1\/workspaces\/[^/]+\/?$/.test(pathname))
    return {running: "Checking workspace access", done: "Checked workspace access", target: pathname.slice("/v1/workspaces/".length).replace(/\/$/, ""), kind: "check"};
  if (url.origin === "https://api.github.com" && /^\/repos\/[^/]+\/[^/]+(?:\/|$)/.test(pathname)) {
    const remaining = pathname.slice("/repos/".length);
    const boundary = remaining.indexOf("/", remaining.indexOf("/") + 1);
    const repo = boundary < 0 ? remaining : remaining.slice(0, boundary);
    const path = boundary < 0 ? "" : remaining.slice(boundary);
    if (method === "POST" && path === "/pulls") return {running: "Opening pull request", done: "Opened pull request", target: repo, kind: "pull-request"};
    if (method === "GET" && (path.startsWith("/git/trees/") || path === "/contents")) return {running: "Listing files", done: "Listed files", target: repo, kind: "list"};
    if (method === "GET" && path.startsWith("/contents/")) return {running: "Reading file", done: "Read file", target: first(path.slice(10)), kind: "read"};
    if (method === "GET" && /\/actions\/jobs\/\d+\/logs$/.test(path)) return {running: "Reading job log", done: "Read job log", target: repo, kind: "read"};
    if (method === "GET" && /^\/actions\/(?:runs|jobs)\//.test(path)) return {running: "Reading CI status", done: "Read CI status", target: repo, kind: "read"};
    if (method === "GET" && path.startsWith("/git/ref/heads/")) return {running: "Checking branch head", done: "Checked branch head", target: repo, kind: "check"};
    if (method === "GET" && path === "") return {running: "Checking repository access", done: "Checked repository access", target: repo, kind: "check"};
  }
  return {running: "Making request", done: "Made request", target: first(target), kind: "request"};
}

function git(args: ToolArgs | undefined): Description {
  const words = args?.args;
  if (Array.isArray(words) && words.length === 2 && words[0] === "rev-parse" && words[1] === "--show-toplevel")
    return {running: "Scoping workspace", done: "Scoped workspace", target: "", kind: "check"};
  if (Array.isArray(words) && (words[0] === "status" || words[0] === "diff"))
    return {running: "Checking changes", done: "Checked changes", target: "", kind: "check"};
  return {running: "Running Git command", done: "Ran Git command", target: "", kind: "command"};
}

function first(text: string | undefined): string {
  return text?.split(/[\r\n]/, 1)[0] ?? "";
}
