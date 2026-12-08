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
