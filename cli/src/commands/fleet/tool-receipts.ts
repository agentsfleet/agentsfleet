import type { StyleOpts } from "../../output/palette.ts";
import { isRecord, isString } from "../../lib/guards.ts";
import { glyph } from "../../output/glyph.ts";
import { RESOURCE_TOOLS, resourceReceipt } from "./tool-resource-receipts.ts";
import { activityText } from "./task-activity.ts";

const PLAN = "update_plan";
// The runner clips argument strings at 256 bytes, at the nearest UTF-8 boundary.
const LAST_UNCLIPPED_BYTES = 252;
const STEP_STATE = new Map([
  ["pending", {label: "Pending", mark: glyph.parked}],
  ["in_progress", {label: "In progress", mark: glyph.live}],
  ["completed", {label: "Done", mark: glyph.ok}],
]);
const SUBAGENT_TOOLS: ReadonlySet<string> = new Set([
  "spawn_agent", "send_input", "followup_task", "wait_agent", "list_agents", "interrupt_agent", "close_agent",
]);
const AGENT_STATE = new Map([
  ["running", "Running"], ["done", "Done"], ["failed", "Failed"], ["interrupted", "Interrupted"], ["closed", "Closed"],
]);

/** Use the plan's submitted steps and the subagents' confirmed receipts. */
export function toolReceipt(name: string, args: Record<string, unknown> | undefined, head: unknown, style: StyleOpts, tail?: unknown): string[] | undefined {
  if (name === PLAN) return planReceipt(args, style);
  const resource = RESOURCE_TOOLS.has(name);
  if ((!resource && !SUBAGENT_TOOLS.has(name)) || !isString(head) || isString(tail)) return undefined;
  if (resource && head === "done") return resourceReceipt(name, head, args)?.map(indent);
  let value: unknown;
  try { value = JSON.parse(head); } catch { return undefined; }
  if (resource) return resourceReceipt(name, value, args)?.map(indent);
  if (name === "list_agents") return agentsListed(value);
  if (!isRecord(value)) return undefined;
  const id = agentId(name === "spawn_agent" ? value["agent_id"] : args?.["target"]);
  if (name === "spawn_agent") return id ? [`  ${id} · Started`] : undefined;
  const label = id ?? "Subagent";
  if (name === "wait_agent") return agentWaited(label, value);
  if (name === "send_input" || name === "followup_task") {
    return typeof value["accepted"] === "boolean" ? [`  ${label} · ${value["accepted"] ? "Input accepted" : "Input declined"}`] : undefined;
  }
  const previous = agentState(value["previous_status"]);
  return previous === undefined ? undefined : [`  ${label} · ${name === "close_agent" ? "Close requested" : "Interrupt requested"} · Previously ${previous.toLowerCase()}`];
}

/** Redacted inputs read as labels. Structured results own their own display. */
export function toolInput(name: string, args: Record<string, unknown> | undefined): string[] {
  if (args === undefined || name === PLAN) return [];
  if (SUBAGENT_TOOLS.has(name)) {
    const target = agentId(args["target"]);
    const message = args["message"];
    return [target, isString(message) ? preview(message) : undefined].flatMap(text => text ? [indent(text)] : []);
  }
  return Object.entries(args).flatMap(([field, value]) => {
    if (!isString(value) && typeof value !== "number" && typeof value !== "boolean") return [];
    const label = field.replaceAll("_", " ");
    return [indent(`${label} · ${isString(value) ? preview(value) : value}`)];
  });
}

function planReceipt(args: Record<string, unknown> | undefined, style: StyleOpts): string[] | undefined {
  const plan = args?.["plan"];
  if (!Array.isArray(plan)) return undefined;
  if (plan.length === 0) return ["  Plan cleared"];
  const rows: string[] = [];
  let done = 0;
  for (const step of plan) {
    if (!isRecord(step) || !isString(step["step"]) || !isString(step["status"])) return undefined;
    const state = STEP_STATE.get(step["status"]);
    if (state === undefined) return undefined;
    if (step["status"] === "completed") done++;
    rows.push(`  ${state.mark(style).render()} ${state.label} · ${activityText(preview(step["step"])).replaceAll("\n", "\n    ")}`);
  }
  const explanation = args?.["explanation"];
  return [`  Plan · ${done}/${plan.length} complete`, ...(isString(explanation) && explanation ? [indent(preview(explanation))] : []), ...rows];
}

function agentId(value: unknown): string | undefined {
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0 ? `Subagent ${value}` : undefined;
}

function agentState(value: unknown): string | undefined {
  return isString(value) ? AGENT_STATE.get(value) : undefined;
}

function agentsListed(value: unknown): string[] | undefined {
  if (!Array.isArray(value)) return undefined;
  if (value.length === 0) return ["  No subagents"];
  const rows: string[] = [];
  for (const entry of value) {
    if (!isRecord(entry)) return undefined;
    const id = agentId(entry["agent_id"]);
    const state = agentState(entry["status"]);
    if (id === undefined || state === undefined) return undefined;
    rows.push(`  ${id} · ${state}`);
  }
  return rows;
}

function agentWaited(label: string, value: Record<string, unknown>): string[] | undefined {
  const state = agentState(value["status"]);
  if (state === undefined) return undefined;
  const report = value["status"] === "done" ? value["answer"] : value["detail"];
  return [`  ${label} · ${state}`, ...(isString(report) && report ? [indent(report)] : [])];
}

function indent(text: string): string {
  return `  ${activityText(text).replaceAll("\n", "\n  ")}`;
}

function preview(text: string): string {
  return Buffer.byteLength(text) > LAST_UNCLIPPED_BYTES ? `${text}…` : text;
}
