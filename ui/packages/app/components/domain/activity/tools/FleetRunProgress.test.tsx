import type { MessageState } from "@assistant-ui/react";
import type { ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { readRunProgress } from "./presentation/run-progress";
import { FleetRunProgress } from "./FleetRunProgress";
import { subagentOutput } from "./SubagentOutput";

type Tool = Extract<MessageState["content"][number], {type: "tool-call"}>;
const STEPS = [{step: "Check line totals", status: "completed"}, {step: "Calculate shipping", status: "in_progress"}, {step: "Report total", status: "pending"}];
const ASSIGNMENT = {message: "Check the line totals"};
const CHILD = {target: 1};
const START = tool("spawn_agent", ASSIGNMENT, '{"agent_id":1}');

function Progress({content, running}: {content: MessageState["content"]; running: boolean}) {
  return <FleetRunProgress progress={readRunProgress(content)} running={running} />;
}

afterEach(cleanup);

it("updates one plan as calls settle and keeps the last confirmed steps after an error", () => {
  const view = render(<Progress content={[tool("update_plan", {plan: STEPS}, "[completed] Check line totals")]} running />);
  const plan = screen.getByRole("region", {name: "Plan"});
  expect(plan.querySelector("details")?.open).toBe(false);
  plan.querySelector("summary")?.click();
  expect(within(plan).getByText("1/3 complete")).toBeTruthy();
  expect(within(plan).getByText("(In progress)")).toBeTruthy();
  const next = tool("update_plan", {explanation: "Shipping received", plan: STEPS.map(step => ({...step, status: "completed"}))}, "Complete");
  view.rerender(<Progress content={[next, {...next, result: {status: "failed"}}, tool("update_plan", {}, "")]}
    running={false} />);
  expect(screen.getByRole("region", {name: "Plan"})).toBe(plan);
  expect(within(plan).getByText("3/3 complete")).toBeTruthy();
  expect(within(plan).getByText("Shipping received")).toBeTruthy();
  const skipped = tool("update_plan", {plan: [{step: "Unknown", status: "skipped"}]}, "Unrecognized");
  view.rerender(<Progress content={[next, skipped]} running />);
  expect(screen.getByRole("region", {name: "Plan"})).toBe(plan);
  view.rerender(<Progress content={[next, tool("update_plan", {plan: []}, "")]} running />);
  expect(screen.queryByRole("region", {name: "Plan"})).toBeNull();
});

it("places each disclosure beside its originating tool group and keeps later receipt updates there", () => {
  const content = [tool("update_plan", {plan: STEPS}, "Plan updated"), START,
    tool("wait_agent", CHILD, '{"status":"done","answer":"Verified"}')];
  const progress = readRunProgress([...content, tool("update_plan", {plan: STEPS.slice(0, 1)}, "Revised")]);
  expect(progress.planIndex).toBe(0);
  const view = render(<FleetRunProgress progress={progress} indices={[0]} running={false} />);
  expect(screen.getByRole("region", {name: "Plan"})).toBeTruthy();
  expect(screen.queryByRole("region", {name: "Subagents"})).toBeNull();
  view.rerender(<FleetRunProgress progress={progress} indices={[1]} running={false} />);
  expect(screen.getByText("Done")).toBeTruthy();
  view.rerender(<FleetRunProgress progress={progress} indices={[2]} running={false} />);
  expect(view.container.textContent).toBe("");
});

it("tracks a subagent's hand-back through listing, close and follow-up without printing JSON", () => {
  const base = [START, tool("wait_agent", CHILD, '{"status":"done","answer":"Notebooks: 42\\nPens: 18"}')];
  const list = tool("list_agents", {}, '[{"agent_id":1,"status":"done"}]');
  const close = tool("close_agent", CHILD, '{"previous_status":"done"}');
  const followup = tool("followup_task", {...CHILD, message: "Check the subtotal"}, '{"accepted":true}');
  const view = render(<Progress content={[...base, list, close]} running={false} />);
  const agents = screen.getByRole("region", {name: "Subagents"});
  expect(within(agents).getByText("Closed")).toBeTruthy();
  expect(agents.querySelector("details p")?.textContent).toBe("Notebooks: 42\nPens: 18");
  expect(agents.textContent).not.toContain('"agent_id"');
  view.rerender(<Progress content={[...base, followup, tool("wait_agent", CHILD, '{"status":"runn')]} running />);
  expect(within(agents).getByText("Running")).toBeTruthy();
  expect(within(agents).getByText("Check the subtotal")).toBeTruthy();
  expect(agents.querySelector("details")).toBeNull();
  view.rerender(<Progress content={[START]} running={false} />);
  expect(within(agents).getByText("Outcome unavailable")).toBeTruthy();
});

it("shows recorded failure details and keeps malformed IDs and control receipts from claiming work", () => {
  const content = [tool("spawn_agent", {}, '{"agent_id":-1}'), tool("list_agents", {}, '[{"agent_id":9,"status":"done"}]'),
    tool("close_agent", {target: 9}, '{"previous_status":"running"}'), tool("wait_agent", {target: 9}, '{"status":"failed","detail":"Model unavailable"}'),
    tool("send_input", {target: 9}, '{"accepted":false}'), tool("wait_agent", {}, '{"status":"interrupted"}'),
    tool("interrupt_agent", {target: 9}, '{"previous_status":"failed"}')];
  render(<Progress content={content} running={false} />);
  const agents = screen.getByRole("region", {name: "Subagents"});
  expect(within(agents).getByRole("listitem").textContent).toContain("Subagent 9");
  expect(within(agents).getByText("Failed")).toBeTruthy();
  expect(within(agents).getByText("Failure details")).toBeTruthy();
  expect(agents.querySelector("details p")?.textContent).toBe("Model unavailable");
});

it("renders an unnamed subagent using the kept output edge and a later wait status", () => {
  const spawn = {...tool("spawn_agent", {}, ""), result: {status: "succeeded", outputTail: '{"agent_id":1}'}};
  const waited = tool("wait_agent", CHILD, '{"status":"interrupted"}');
  render(<Progress content={[spawn, waited]} running={false} />);
  const agents = screen.getByRole("region", {name: "Subagents"});
  expect(within(agents).getByText("Subagent 1")).toBeTruthy();
  expect(within(agents).getByText("Interrupted")).toBeTruthy();
});

it("marks a clipped long hand-back terminal only when both recorded edges establish its shape", () => {
  const wait = tool("wait_agent", CHILD, "");
  const partial = {status: "succeeded", outputHead: '{"status":"done","answer":"A long'};
  const view = render(<Progress content={[START, {...wait, result: partial}]} running={false} />);
  expect(screen.getByText("Outcome unavailable")).toBeTruthy();
  view.rerender(<Progress content={[START, {...wait, result: {...partial, outputTail: 'answer"}'}}]} running={false} />);
  expect(screen.getByText("Done")).toBeTruthy();
  expect(screen.getByText("The recorded answer was shortened.")).toBeTruthy();
});

it("distinguishes a clipped failure from unsupported clipped receipts", () => {
  const wait = tool("wait_agent", CHILD, "");
  const result = (outputHead: string) => ({...wait, result: {status: "succeeded", outputHead, outputTail: 'ending"}'}});
  const view = render(<Progress content={[START, result('{"status":"failed","detail":"Long')]} running={false} />);
  expect(screen.getByText("Failed")).toBeTruthy();
  expect(screen.getByText("The recorded error detail was shortened.")).toBeTruthy();
  view.rerender(<Progress content={[START, result('{"status":"unknown","text":"Long')]} running={false} />);
  expect(screen.getByText("Outcome unavailable")).toBeTruthy();
});

it.each([
  ["spawn_agent", '{"agent_id":1}', "Subagent 1 started"],
  ["wait_agent", '{"status":"running"}', "Subagent · Running"],
  ["wait_agent", '{"status":"done","answer":"Found it."}', "Found it."],
  ["wait_agent", '{"status":"failed","detail":"Model unavailable"}', "Model unavailable"],
  ["send_input", '{"accepted":true}', "Subagent · Input accepted"],
  ["followup_task", '{"accepted":false}', "Subagent · Input declined"],
  ["close_agent", '{"previous_status":"running"}', "Close requested"],
  ["interrupt_agent", '{"previous_status":"done"}', "Interrupt requested"],
  ["list_agents", "[]", "No subagents"],
  ["list_agents", '[{"agent_id":1,"status":"done"}]', "Subagent 1 · Done"],
])("reads %s receipts without interpreting their contents as markup", (name, output, text) => {
  const {container} = render(<>{subagentOutput(name, output)}</>);
  expect(container.textContent).toContain(text);
});

function tool(toolName: string, args: ToolArgs, outputHead: string): Tool {
  return {type: "tool-call", toolCallId: toolName, toolName, args, argsText: JSON.stringify(args), result: {status: "succeeded", outputHead}};
}
