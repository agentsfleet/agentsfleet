import type { MessageState } from "@assistant-ui/react";
import type { ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import type { CellState } from "../copy/tool-call-copy";
import { readToolResult, type ToolResult } from "../../replies/fleetReplyMessage";
import { formatElapsed } from "@/lib/turns/run-figures-format";
import { CELL_STATE, cellState, toolCopy } from "../copy/tool-call-copy";
import { ARGS_NOT_RECORDED, TOOL_NAME } from "./tool-call-shape";
import { pathArg, scalarArg, stringArg } from "./tool-call-text";
import { recordedSessionId, scheduleReceipt } from "./tool-receipts";
import { isCommand, makesGood } from "./tool-recovery";
import { scheduleStateText } from "@/lib/api/schedule-status";
import { CATALOG_ACTIVITY, type ActivityKind } from "./tool-catalog-activity";

type Description = {running: string; done: string; target: string; kind: ActivityKind};
export type ToolActivity = {label: string; target: string; kind: ActivityKind; state: CellState; sessionOpen?: boolean};
const KNOWN: ReadonlySet<string> = new Set(Object.values(TOOL_NAME));
// The finished coordination turn uses the work disclosure; its steps name the actual calls.
const COORDINATION: ReadonlySet<string> = new Set([TOOL_NAME.FLEET_STEER, TOOL_NAME.FLEET_ACTIVITY]);
const PREFIX = {[CELL_STATE.FAILED]: "Failed", [CELL_STATE.INTERRUPTED]: "Interrupted", [CELL_STATE.SETTLED]: "Outcome unavailable",
  [CELL_STATE.RECOVERED]: "Tried"};
const PRIORITY: Record<CellState, number> = {running: 4, failed: 3, interrupted: 2, settled: 1, recovered: 0, succeeded: 0};

/** Activity reads bounded input fields; expanded details own diff and output parsing. */
export function toolActivity(name: string, args: ToolArgs | undefined, state: CellState): ToolActivity {
  const description = describe(name, args);
  const label = state === CELL_STATE.SUCCEEDED ? description.done : state === CELL_STATE.RUNNING ? description.running
    : `${PREFIX[state]}: ${description.running.toLowerCase()}`;
  return {label, target: description.target, kind: description.kind, state};
}

/** Targets and raw tool names belong in the disclosure. */
export function toolActivityLabel(activity: ToolActivity, expanded = false): string {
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
  return state === CELL_STATE.SUCCEEDED && name !== TOOL_NAME.SHELL ? CELL_STATE.SETTLED : state;
}

/** Interpret the tool's own receipt separately from the action it attempted. */
export function receiptActivity(name: string, args: ToolArgs | undefined, state: CellState, outcome: ToolResult | undefined): ToolActivity {
  const activity = toolActivity(name, args, state);
  // A command that ran keeps its exit; a call that never took effect must not read as done.
  if (state === CELL_STATE.RECOVERED) return outcome?.exitCode ? {...activity, label: `${describe(name, args).done} (exit ${outcome.exitCode})`} : activity;
  if (name === TOOL_NAME.REQUEST_ACCESS && outcome?.status === CELL_STATE.SUCCEEDED && typeof args?.name === "string"
    && outcome.outputHead === `${args.name} is already approved for this fleet, and this run holds it.`) {
    return {...activity, kind: "approved-access"};
  }
  if (name === TOOL_NAME.RUN_COMMAND && state === CELL_STATE.SETTLED && recordedSessionId(outcome) !== undefined)
    return {...activity, label: "Started command", sessionOpen: true};
  if (name === TOOL_NAME.MANAGE_PROCESS && outcome?.status === CELL_STATE.SUCCEEDED)
    return {...toolActivity(name, args, CELL_STATE.SUCCEEDED), state};
  const schedule = scheduleReceipt(name, outcome);
  if (schedule) return {...activity, label: `Schedule · ${scheduleStateText(schedule)}`, target: schedule.message};
  if (name === TOOL_NAME.CRON_REMOVE && state === CELL_STATE.SUCCEEDED && outcome?.outputHead !== "done")
    return {...activity, label: "Requested schedule removal"};
  return activity;
}

type GroupActivity = ToolActivity & {recoveredCalls?: ReadonlySet<string>};

/** A failed step that a later step in this group made good reads as recovered, and the group as work done. */
export function toolGroupActivity(content: MessageState["content"], indices: readonly number[], running: boolean,
  wallMs?: number | null, failedCommandId?: string): GroupActivity {
  const calls = indices.flatMap(index => {const part = content[index]; return part?.type === "tool-call" ? [part] : [];});
  const receipts = calls.map(call => {
    const result = readToolResult(call.result);
    const state = recordedToolState(call.toolName, result, running && call.result === undefined);
    return {call, result, state};
  });
  const lastSuccess = receipts.findLastIndex(receipt => receipt.state === CELL_STATE.SUCCEEDED);
  // A group that ends on a failure recovered nothing.
  const canRecover = receipts.at(-1)?.state !== CELL_STATE.FAILED;
  // A successful non-shell step cannot clear a group in which every command failed.
  const commandWorked = receipts.some(({call, state}) => isCommand(call.toolName) && state === CELL_STATE.SUCCEEDED);
  const madeGood = (index: number, by: CellState) => {
    const failed = receipts[index];
    return failed !== undefined && receipts.slice(index + 1).some(({call, state}) => state === by && makesGood(failed.call, call));
  };
  const recoveredCalls = new Set<string>();
  let state: CellState = CELL_STATE.SUCCEEDED;
  let active: ToolActivity | undefined;
  let activeCount = 0;
  let firstFailure: (typeof calls)[number] | undefined;
  let firstProbe: (typeof calls)[number] | undefined;
  let failures = 0;
  let commands = 0;
  for (const [index, {call, result, state: current}] of receipts.entries()) {
    if (isCommand(call.toolName)) commands++;
    const exited = isCommand(call.toolName) && !!result?.exitCode;
    if (current === CELL_STATE.FAILED && canRecover && call.toolCallId !== failedCommandId &&
        (exited ? commandWorked && index < lastSuccess : madeGood(index, CELL_STATE.SUCCEEDED))) {
      recoveredCalls.add(call.toolCallId);
      continue;
    }
    if (current === CELL_STATE.RUNNING) {active ??= toolActivity(call.toolName, call.args, current); activeCount++; continue;}
    if (current === CELL_STATE.FAILED) {
      // A real tool error explains a failed group better than an earlier probe or one being retried now.
      if (exited || madeGood(index, CELL_STATE.RUNNING)) firstProbe ??= call;
      else firstFailure ??= call;
      failures++;
    }
    if (PRIORITY[current] > PRIORITY[state]) state = current;
  }
  // The call that is running may still recover these, so only a tool error nothing is retrying outranks it.
  const toolFailure = firstFailure;
  firstFailure ??= firstProbe;
  const recovery = recoveredCalls.size ? {recoveredCalls} : {};
  if (active && !toolFailure) {
    const target = activeCount === 1 ? active.target : [active.target, `${activeCount} active`].filter(Boolean).join(" · ");
    return {...active, target, ...recovery};
  }
  const single = calls[0];
  if (calls.length === 1 && single && (state !== CELL_STATE.SUCCEEDED || (KNOWN.has(single.toolName) && !COORDINATION.has(single.toolName)))) {
    return receiptActivity(single.toolName, single.args, state, readToolResult(single.result));
  }
  if (state === CELL_STATE.SUCCEEDED && calls.length === 2
    && calls[0]?.toolName === TOOL_NAME.WEB_SEARCH && calls[1]?.toolName === TOOL_NAME.WEB_FETCH) {
    return {label: "Searched the web and read a page", target: "", kind: "request", state};
  }
  const tools = calls.length - commands;
  const counts = [tools ? `${tools} ${tools === 1 ? "tool" : "tools"}` : "", commands ? `${commands} ${commands === 1 ? "command" : "commands"}` : ""].filter(Boolean).join(", ");
  if (firstFailure) {
    const label = tools === 0 ? `${failures} of ${commands} commands failed` : `${failureSummary(firstFailure, failures)} · ${counts}`;
    return {label, target: "", state, kind: "tool", ...recovery};
  }
  const worked = wallMs != null && Number.isFinite(wallMs) && wallMs >= 0 ? `Worked for ${formatElapsed(wallMs)}` : "Worked";
  const outcome = state === CELL_STATE.SUCCEEDED ? worked : state === CELL_STATE.INTERRUPTED ? "Interrupted" : "Outcome unavailable";
  const recovered = state === CELL_STATE.SUCCEEDED && recoveredCalls.size > 0;
  return {label: counts ? `${outcome} · ${counts}` : "Tool activity", target: "",
    state: calls.length === 0 || recovered ? CELL_STATE.SETTLED : state,
    kind: recovered && !tools ? "command" : "tool", ...recovery};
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
      return {
        running: "Running command",
        done: "Ran command",
        target: first(
          name === TOOL_NAME.SHELL
            ? stringArg(args, "command")
            : (stringArg(args, "command_line") ?? stringArg(args, "cmd")),
        ),
        kind: "command",
      };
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
    case TOOL_NAME.FLEET_STEER: return {running: "Sending fleet message", done: "Sent fleet message", target: "", kind: "tool"};
    case TOOL_NAME.CRON_UPDATE: return {...scheduleUpdate(args?.paused), target: stringArg(args, "schedule_id") ?? ""};
    case TOOL_NAME.MANAGE_PROCESS: {
      const session = scalarArg(args, "process_id") ?? scalarArg(args, "session_id");
      const sending = !!(stringArg(args, "input") ?? stringArg(args, "chars"));
      return {running: sending ? "Sending session input" : "Reading session output", done: sending ? "Sent session input" : "Read session output",
        target: session === undefined ? "" : `session ${session}`, kind: "command"};
    }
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

function catalogTarget(name: string, args: ToolArgs | undefined): string {
  switch (name) {
    case TOOL_NAME.LIST_MCP_RESOURCES: case TOOL_NAME.LIST_MCP_RESOURCE_TEMPLATES:
      return first(stringArg(args, "server"));
    case TOOL_NAME.TASK_START: return first(stringArg(args, "title"));
    case TOOL_NAME.SCHEDULE: case TOOL_NAME.CRON_ADD: return first(stringArg(args, "message"));
    case TOOL_NAME.CRON_REMOVE: case TOOL_NAME.CRON_RUN: case TOOL_NAME.CRON_RUNS: return first(stringArg(args, "schedule_id"));
    case TOOL_NAME.IMAGE: case TOOL_NAME.LS: return pathArg(args);
    case TOOL_NAME.FIND: case TOOL_NAME.GREP:
      return [first(stringArg(args, "pattern")), pathArg(args) || first(stringArg(args, "glob"))].filter(Boolean).join(" · ");
    case TOOL_NAME.TOOL_SEARCH: return first(stringArg(args, "query"));
    case TOOL_NAME.ASK_USER: return first(stringArg(args, "question"));
    default: return "";
  }
}

function scheduleUpdate(paused: ToolArgs[string] | undefined): Description {
  if (paused === true) return {running: "Pausing schedule", done: "Paused schedule", target: "", kind: "schedule"};
  if (paused === false) return {running: "Resuming schedule", done: "Resumed schedule", target: "", kind: "schedule"};
  return {running: "Updating schedule", done: "Updated schedule", target: "", kind: "schedule"};
}

function request(args: ToolArgs | undefined): Description {
  const method = stringArg(args, "method") ?? "GET";
  const raw = stringArg(args, "url");
  let url: URL;
  try {url = new URL(raw ?? "");} catch {return {running: "Making request", done: "Made request", target: raw === undefined ? ARGS_NOT_RECORDED : "", kind: "request"};}
  if (url.protocol !== "https:" && url.protocol !== "http:") return {running: "Making request", done: "Made request", target: "", kind: "request"};
  const target = `${method} ${url.origin}${url.pathname}`;
  if (method === "GET" && ["/healthz", "/readyz"].includes(url.pathname))
    return {running: "Checking environment", done: "Checked environment", target: url.origin, kind: "check"};
  if (method === "GET" && /^\/v1\/workspaces\/[^/]+\/?$/.test(url.pathname))
    return {running: "Checking workspace access", done: "Checked workspace access", target: url.pathname.slice("/v1/workspaces/".length).replace(/\/$/, ""), kind: "check"};
  if (url.origin === "https://api.github.com" && /^\/repos\/[^/]+\/[^/]+(?:\/|$)/.test(url.pathname)) {
    const remaining = url.pathname.slice("/repos/".length);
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
  const bounded = (text ?? "").slice(0, 256);
  const newline = bounded.search(/[\r\n]/);
  return newline < 0 ? bounded : bounded.slice(0, newline);
}
