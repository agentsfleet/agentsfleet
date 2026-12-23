import type { MessageState } from "@assistant-ui/react";
import type { ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { readRunProgress } from "./presentation/run-progress";
import { FleetRunProgress } from "./FleetRunProgress";
import { subagentOutput } from "./SubagentOutput";
import { FleetScopeProvider } from "../../conversation/stream/FleetScope";
import { assignmentPreview, fullAssignment, titleReport } from "@/tests/helpers/subagent-title-comparison";

type Tool = Extract<MessageState["content"][number], {type: "tool-call"}>;
const STEPS = [{step: "Check line totals", status: "completed"}, {step: "Calculate shipping", status: "in_progress"}, {step: "Report total", status: "pending"}];
const ASSIGNMENT = {message: "Check the line totals"};
const CHILD = {target: 1};
const START = tool("spawn_agent", ASSIGNMENT, '{"agent_id":1}');

function Progress({content, running}: {content: MessageState["content"]; running: boolean}) {
  return <FleetRunProgress progress={readRunProgress(content)} running={running} />;
}

afterEach(() => {cleanup(); vi.unstubAllGlobals();});

it("renders the recorded title comparison as a numbered hand-back and reads the missing assignment only on request", async () => {
  const read = vi.fn(async () => Response.json({arguments: {message: fullAssignment}, output: '{"agent_id":1}'}));
  vi.stubGlobal("fetch", read);
  const start = {...tool("spawn_agent", {message: assignmentPreview}, ""), result: {status: "succeeded", outputHead: '{"agent_id":1}', callId: "1:1"}};
  const completed = tool("wait_agent", CHILD, JSON.stringify({status: "done", answer: titleReport}));
  const content = [start, completed, tool("close_agent", CHILD, '{"previous_status":"done"}')];
  render(<FleetScopeProvider workspaceId="workspace" fleetId="fleet"><FleetRunProgress turnId="turn" running={false} progress={readRunProgress(content)} /></FleetScopeProvider>);
  expect(read).not.toHaveBeenCalled();
  expect(screen.getByText(assignmentPreview + "…")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", {name: "Read full assignment"}));
  expect(await screen.findByText(fullAssignment)).toBeTruthy();
  expect(read.mock.calls).toHaveLength(1);
  expect(document.querySelectorAll("details ol > li")).toHaveLength(3);
  expect(Array.from(document.querySelectorAll("details ol strong"), node => node.textContent)).toEqual(["Byte-identical:", "First differing position:", "Lengths:"]);
  fireEvent.click(screen.getByRole("button", {name: "Show preview"}));
  expect(screen.queryByText(fullAssignment)).toBeNull();
});

it("opens a clipped wait receipt from its original call and preserves the recorded fallback on a failed read", async () => {
  const read = vi.fn().mockResolvedValueOnce(Response.json({output: JSON.stringify({status: "failed", detail: "Check `Research: notes`."})}))
    .mockResolvedValueOnce(new Response("", {status: 404}));
  vi.stubGlobal("fetch", read);
  const wait = {...tool("wait_agent", CHILD, ""), result: {status: "succeeded", callId: "1:3", outputHead: '{"status":"failed","detail":"Long', outputTail: 'ending"}'}};
  render(<FleetScopeProvider workspaceId="workspace" fleetId="fleet"><FleetRunProgress turnId="turn" running={false} progress={readRunProgress([START, wait])} /></FleetScopeProvider>);
  fireEvent.click(screen.getByText("Failure details"));
  fireEvent.click(screen.getByRole("button", {name: "Read full report"}));
  expect((await screen.findByText("Research: notes")).tagName).toBe("CODE");
  fireEvent.click(screen.getByRole("button", {name: "Show preview"}));
  fireEvent.click(screen.getByRole("button", {name: "Read full report"}));
  expect(await screen.findByText("Full report unavailable.")).toBeTruthy();
  expect(screen.getByText("The recorded error detail was shortened.")).toBeTruthy();
});

it("drops a pending full report when the turn changes and reads the new turn only when requested", async () => {
  let finish!: (response: Response) => void;
  const pending = new Promise<Response>(resolve => {finish = resolve;});
  const read = vi.fn().mockReturnValueOnce(pending)
    .mockResolvedValueOnce(Response.json({output: JSON.stringify({status: "done", answer: "Second turn."})}));
  vi.stubGlobal("fetch", read);
  const clipped = {...tool("wait_agent", CHILD, ""), result: {status: "succeeded", callId: "1:3", outputHead: '{"status":"done","answer":"Long', outputTail: 'ending"}'}};
  const content = [START, tool("run_command", {command_line: "echo ok"}, "ok"), clipped];
  const progress = (turnId: string) => <FleetScopeProvider workspaceId="workspace" fleetId="fleet">
    <FleetRunProgress turnId={turnId} running={false} progress={readRunProgress(content)} /></FleetScopeProvider>;
  const view = render(progress("first"));
  fireEvent.click(screen.getByText("Read hand-back"));
  fireEvent.click(screen.getByRole("button", {name: "Read full report"}));
  const signal = read.mock.calls[0]?.[1]?.signal as AbortSignal;
  expect(signal.aborted).toBe(false);
  view.rerender(progress("second"));
  expect(signal.aborted).toBe(true);
  finish(Response.json({output: JSON.stringify({status: "done", answer: "First turn."})}));
  fireEvent.click(screen.getByRole("button", {name: "Read full report"}));
  expect(await screen.findByText("Second turn.")).toBeTruthy();
  expect(screen.queryByText("First turn.")).toBeNull();
  expect(read.mock.calls.map(([url]) => url)).toEqual([
    expect.stringContaining("/first/items/1%3A3"), expect.stringContaining("/second/items/1%3A3"),
  ]);
});

it("keeps untrusted report HTML inert and formats inline code in the tool receipt", () => {
  const answer = "1. **Title:** `Research: notes`\n2. ![diagram](https://example.test/track.png)\n3. <iframe src='https://example.test'></iframe>";
  const {container} = render(<>{subagentOutput("wait_agent", JSON.stringify({status: "done", answer}))}</>);
  expect(container.querySelector("ol li strong")?.textContent).toBe("Title:");
  expect(container.querySelector("li code")?.textContent).toBe("Research: notes");
  expect(container.querySelector("iframe, img")).toBeNull();
});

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
