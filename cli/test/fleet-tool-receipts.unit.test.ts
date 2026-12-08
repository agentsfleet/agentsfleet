import { expect, it } from "bun:test";
import { ColorMode } from "../src/output/capability.ts";
import { ToolActivityPrinter } from "../src/commands/fleet/tool-activity.ts";
import { toolInput, toolReceipt } from "../src/commands/fleet/tool-receipts.ts";

const START = "tool_call_started";
const PROGRESS = "tool_call_progress";
const COMPLETE = "tool_call_completed";
const PLAN = "update_plan";
const PLAIN = {mode: ColorMode.NONE};
const OK = {status: "succeeded"};

it("uses the plan's live arguments to print one colored checklist and ignores a stale frame after completion", () => {
  const lines: string[] = [];
  const printer = new ToolActivityPrinter(text => lines.push(text), {mode: ColorMode.XTERM256});
  const plan = {name: PLAN, call_id: "one"};
  const args = {explanation: "Shipping received", plan: [
    {step: "Subtotal", status: "completed"}, {step: "Shipping", status: "in_progress"}, {step: "Total", status: "pending"},
  ]};
  printer.frame(START, {...plan, args_redacted: args});
  printer.frame(PROGRESS, {...plan, elapsed_ms: 15});
  printer.frame(COMPLETE, {...plan, ...OK});
  printer.frame(PROGRESS, {...plan, elapsed_ms: 20});
  printer.history({calls: [{...plan, ...OK, arguments: args}]});
  expect(lines).toHaveLength(3);
  expect(lines[1]).toContain("15ms");
  expect(lines[2]).toContain("Plan · 1/3 complete\n  Shipping received");
  expect(lines[2]).toContain("\x1b[38;5;78m✓\x1b[0m Done · Subtotal");
  expect(lines[2]).not.toContain('"status"');
  expect(toolReceipt(PLAN, {plan: []}, "", PLAIN)).toEqual(["  Plan cleared"]);
});

it("prints a plain subagent hand-back with the target, newlines and no terminal control codes", () => {
  const lines: string[] = [];
  const printer = new ToolActivityPrinter(text => lines.push(text));
  const call = {name: "wait_agent", call_id: "one"};
  printer.frame(START, {...call, args_redacted: {target: 1}});
  printer.frame(COMPLETE, {...call, ...OK, output_head: '{"status":"done","answer":"One line\\nAnother \\u001b[2Jline"}'});
  expect(lines[1]).toContain("Subagent 1 · Done\n  One line\n  Another line");
  expect(lines.join("\n")).not.toContain("\x1b");
});

it("previews scalar inputs with the runner's clipping mark and suppresses duplicate progress", () => {
  expect(toolInput("file_read", {path: "é".repeat(128), follow_symlinks: false, offset: 10, options: {limit: 20}}))
    .toEqual([`  path · ${"é".repeat(128)}…`, "  follow symlinks · false", "  offset · 10"]);
  expect(toolInput("spawn_agent", {message: "Review totals"})).toEqual(["  Review totals"]);
  const lines: string[] = [];
  const printer = new ToolActivityPrinter(text => lines.push(text));
  for (let index = 0; index < 601; index++) {
    printer.frame(PROGRESS, {name: "shell", call_id: String(index), elapsed_ms: 18});
  }
  printer.frame(PROGRESS, {name: "shell", call_id: "600", elapsed_ms: 18});
  expect(lines).toHaveLength(601);
});

it.each([
  ["spawn_agent", '{"agent_id":1}', "Subagent 1 · Started"],
  ["list_agents", '[{"agent_id":1,"status":"done"}]', "Subagent 1 · Done"],
  ["list_agents", "[]", "No subagents"],
  ["wait_agent", '{"status":"running"}', "Subagent 1 · Running"],
  ["wait_agent", '{"status":"failed","detail":"Offline"}', "Offline"],
  ["send_input", '{"accepted":true}', "Input accepted"],
  ["followup_task", '{"accepted":false}', "Input declined"],
  ["close_agent", '{"previous_status":"done"}', "Close requested"],
  ["interrupt_agent", '{"previous_status":"running"}', "Interrupt requested"],
])("renders %s receipts as text", (name, output, expected) => {
  expect(toolReceipt(name, {target: 1}, output, PLAIN)?.join("\n")).toContain(expected);
});

it.each([
  [PLAN, undefined, undefined], [PLAN, {plan: [5]}, undefined],
  [PLAN, {plan: [{step: "Unknown", status: "skipped"}]}, undefined],
  ["spawn_agent", undefined, '{"agent_id":0}'], ["wait_agent", undefined, '{"status":"pending"}'],
  ["wait_agent", undefined, '{"status":"running'], ["wait_agent", undefined, "null"],
  ["list_agents", undefined, "{}"], ["list_agents", undefined, "[false]"],
  ["list_agents", undefined, '[{"agent_id":1,"status":"pending"}]'],
  ["send_input", undefined, '{"accepted":"false"}'], ["interrupt_agent", undefined, "{}"],
])("keeps an unrecognized %s receipt available as recorded output", (name, args, output) => {
  expect(toolReceipt(name, args, output, PLAIN)).toBeUndefined();
});

const scheduled = {schedule_id: "wake-1", fleet_id: "fleet-1", cron: "0 9 9 12 *", timezone: "UTC", message: "Check the Linkwarden title",
  status: "active", sync: "synced", description: "At 9 AM UTC", run_state: "scheduled",
  next_run_at: "2026-12-09T09:00:00Z", created_at: "2026-12-08T09:00:00Z", updated_at: "2026-12-08T09:00:00Z"};
const trigger = {id: "trigger-1", kind: "app_event", source: "github", repositories: ["agentsfleet/linkwarden"],
  events: ["pull_request"], created_at: scheduled.created_at};
const turn = {turn_id: "turn-7", status: "processed", created_at: scheduled.created_at, response_excerpt: "Done"};

it("formats set, list, remove and empty receipts through live completion and saved turn history", () => {
  const calls = [
    {name: "schedule", arguments: {message: scheduled.message}, output_head: JSON.stringify(scheduled)},
    {name: "cron_list", arguments: {}, output_head: JSON.stringify({schedules: [scheduled]})},
    {name: "cron_remove", arguments: {schedule_id: scheduled.schedule_id}, output_head: "done"},
    {name: "cron_list", arguments: {}, output_head: '{"schedules":[]}'},
  ].map((call, index) => ({...call, call_id: String(index), ...OK}));
  const saved: string[] = [], live: string[] = [];
  new ToolActivityPrinter(line => saved.push(line)).history({calls});
  const printer = new ToolActivityPrinter(line => live.push(line));
  for (const call of calls) {
    printer.frame(START, {name: call.name, call_id: call.call_id, args_redacted: call.arguments});
    printer.frame(COMPLETE, call);
  }
  expect(live.filter(line => line.includes("succeeded"))).toEqual(saved);
  for (const [index, label] of ["Scheduled · Next run: 2026-12-09T09:00:00Z", scheduled.message, "Schedule removed · wake-1", "No schedules"].entries())
    expect(saved[index]).toContain(label);
  expect(saved.join("\n")).not.toContain("{");
});

it.each([
  ["cron_add", {...scheduled, sync: "syncing", run_state: "activation_pending"}, "Activation pending"],
  ["cron_add", {...scheduled, sync: "failed", run_state: "next_run_unavailable", last_error: "Scheduler offline"}, "Registration failed"],
  ["cron_update", {...scheduled, status: "paused", sync: "syncing"}, "Pause requested"],
  ["cron_update", {...scheduled, status: "paused", sync: "failed"}, "Pause failed"],
  ["cron_remove", {...scheduled, status: "deleting", sync: "syncing"}, "Removal requested"],
  ["cron_remove", {...scheduled, status: "deleting", sync: "failed"}, "Removal failed"],
  ["cron_remove", {...scheduled, status: "removed"}, "Removed"],
] as const)("keeps %s in its recorded state without promising another run", (name, value, state) => {
  const lines = toolReceipt(name, {}, JSON.stringify(value), PLAIN)?.join("\n");
  expect(lines).toContain(state);
  expect(lines).not.toContain("Next run:");
});

it.each([
  ["cron_run", {turn_id: "turn-7"}, "Queued schedule run · turn-7"],
  ["cron_runs", {items: [turn]}, "turn-7 · processed"],
  ["cron_runs", {items: []}, "No schedule runs"],
  ["trigger_add", trigger, "app_event · github · agentsfleet/linkwarden, pull_request"],
  ["trigger_list", {items: [trigger]}, "trigger-1"],
  ["trigger_list", {items: []}, "No triggers"],
  ["fleet_activity", {items: [{name: "reviewer", fleet_id: "fleet-1", status: "active"}]}, "reviewer · active · fleet-1"],
  ["fleet_activity", {items: [turn]}, "Done"],
  ["fleet_activity", {items: []}, "No fleets"],
] as const)("formats a recorded %s resource", (name, value, expected) => {
  expect(toolReceipt(name, undefined, JSON.stringify(value), PLAIN)?.join("\n")).toContain(expected);
});

it("keeps unrecognized and truncated receipts as evidence and neutralizes terminal controls in validated fields", () => {
  expect(toolReceipt("cron_remove", undefined, "done", PLAIN, "done")).toBeUndefined();
  expect(toolReceipt("trigger_remove", {}, "done", PLAIN)).toEqual(["  Trigger removed"]);
  expect(toolReceipt("fleet_activity", {fleet_id: "fleet-1"}, '{"items":[]}', PLAIN)).toEqual(["  No recent turns"]);
  for (const [name, raw] of [["cron_list", "[]"], ["cron_list", "{}"], ["cron_list", '{"schedules":[{}]}'],
    ["cron_run", "{}"], ["cron_runs", '{"items":[null]}'], ["trigger_add", "{}"], ["schedule", "done"]] as const) {
    expect(toolReceipt(name, undefined, raw, PLAIN)).toBeUndefined();
  }
  expect(toolReceipt("schedule", {}, JSON.stringify({...scheduled, message: "Check \x1b[2Jtitle"}), PLAIN)?.join("\n")).toContain("Check title");
});
