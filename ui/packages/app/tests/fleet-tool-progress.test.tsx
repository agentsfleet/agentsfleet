import { ev, mockStream, renderThread, threadElement } from "./fleet-thread/harness";
import { expect, it } from "vitest";
import { fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { FleetToolCall, FleetTurnStatus } from "@/lib/streaming/fleet-stream-row";
import { TOOL_CALL_STATUS } from "@/lib/streaming/fleet-stream-tool-trace";
import { TOOL_NAME } from "@/components/domain/activity/tools/presentation/tool-call-shape";
import { TOOL_CALLS_LABEL } from "@/components/domain/activity/tools/FleetToolCalls";

const COMMAND = "nproc; cat /proc/loadavg";
const OUTPUT = "8\n0.08 0.04 0.00 1/199 6";
const {SUCCEEDED, FAILED, INTERRUPTED} = TOOL_CALL_STATUS;

function call(overrides: Partial<FleetToolCall> = {}): FleetToolCall {
  return {name: TOOL_NAME.SHELL, args: {command: COMMAND}, startedAtMs: Date.now(),
    done: true, status: SUCCEEDED, ms: 100, outputHead: OUTPUT, ...overrides};
}
function show(tools: FleetToolCall[], status: FleetTurnStatus = "processed") {
  mockStream([ev({id: "progress-event", role: "user", actor: "operator", text: "Check performance", status, tools})]);
}
function openGroup(): void { fireEvent.click(screen.getByRole("button", {name: /^Tool activity:/})); }
const rows = () => within(screen.getByRole("list", {name: TOOL_CALLS_LABEL})).getAllByRole("listitem");
function command(row: HTMLElement): HTMLElement {
  const button = row.querySelector("[data-command-heading]")?.closest("button");
  if (!button) throw new Error("tool action has no disclosure");
  return button;
}

it("groups calls behind one disclosure with keyboard-accessible individual command details", async () => {
  show([call(), call({name: TOOL_NAME.HTTP_REQUEST, status: FAILED}), call({name: "custom_check"})]);
  renderThread();
  const group = screen.getByRole("button", {name: /^Tool activity:/});
  expect(group.textContent).toBe("Worked · 3 steps");
  expect(group.getAttribute("aria-expanded")).toBe("false");
  expect(screen.queryByRole("list", {name: TOOL_CALLS_LABEL})).toBeNull();
  const user = userEvent.setup();
  group.focus(); await user.keyboard("{Enter}");
  const [shell, request, custom] = rows();
  expect(rows()).toHaveLength(3);
  expect(command(shell!).textContent).toContain(`Ran command ${COMMAND} Success`);
  expect(command(request!).textContent).toContain("Tried making request");
  expect(within(command(request!)).getByText("Tried making request").className).not.toContain("sr-only");
  expect(command(custom!).textContent).toContain("Used custom_check Success");
  expect(within(shell!).queryByText("0.08 0.04 0.00 1/199 6")).toBeNull();
  expect(within(shell!).queryByRole("heading", {name: "Input"})).toBeNull();
  const first = command(shell!);
  first.focus(); await user.keyboard("{Enter}");
  expect(first.getAttribute("aria-expanded")).toBe("true");
  expect(shell!.textContent).toContain(COMMAND);
  expect(shell!.textContent).toContain("0.08 0.04 0.00 1/199 6");
  expect(shell!.querySelector('[data-slot="terminal-block"]')?.getAttribute("data-state")).toBe("done");
  expect(command(request!).getAttribute("aria-expanded")).toBe("false");
  await user.click(first);
  expect(within(shell!).queryByText("0.08 0.04 0.00 1/199 6")).toBeNull();
  expect(within(shell!).queryByRole("heading", {name: "Input"})).toBeNull();
  await user.click(group);
  expect(screen.queryByRole("list", {name: TOOL_CALLS_LABEL})).toBeNull();
});

it("keeps open details and row identity stable while another call streams and settles", async () => {
  const first = call({callId: "first"});
  const second = call({callId: "second", name: TOOL_NAME.HTTP_REQUEST, done: false, status: undefined, ms: null});
  show([first, second], "received");
  const view = renderThread();
  expect(screen.getByRole("button", {name: /^Tool activity:/}).textContent).toContain("Making request");
  openGroup();
  const [finished, streaming] = rows();
  expect(streaming!.getAttribute("data-state")).toBe("running");
  expect(command(streaming!).textContent).toContain("Making request");
  expect(document.querySelectorAll('[data-tool-shimmer="true"]')).toHaveLength(0);
  expect(streaming?.querySelector('[data-chat-loading="true"]')).toBeTruthy();
  await userEvent.setup().click(command(finished!));
  show([first, {...second, done: true, status: SUCCEEDED, ms: 200}, call({callId: "third"})]);
  view.rerender(threadElement());
  expect(rows()).toHaveLength(3);
  expect(rows()[0]).toBe(finished); expect(rows()[1]).toBe(streaming);
  expect(command(finished!).getAttribute("aria-expanded")).toBe("true");
  expect(command(streaming!).textContent).toContain("Made request");
  expect(document.querySelectorAll('[data-tool-shimmer="true"]')).toHaveLength(0);
  expect(screen.getByRole("button", {name: /^Tool activity:/}).textContent).toContain("Worked · 1 tool, 2 commands");
});

it.each([[FAILED, "Failed"], [INTERRUPTED, "Interrupted"]] as const)(
  "keeps the %s command line out of the collapsed group's accessible name", (status, word) => {
    show([call({status})], status === FAILED ? "fleet_error" : "cancelled");
    renderThread();
    const title = `${word}: running command${status === FAILED ? " · 1 command" : ""}`;
    const group = screen.getByRole("button", {name: `Tool activity: ${title}`});
    expect(within(group).getByText(title).classList.contains("text-fleet-failure")).toBe(false);
    expect(group.querySelector(".text-attention svg")).toBeTruthy();
    fireEvent.click(group);
    expect(screen.getByRole("list", {name: TOOL_CALLS_LABEL}).textContent).toContain(COMMAND);
  });

it("keeps repeated failures separate and reveals only the command the reader opens", async () => {
  const url = "https://api.fly.io/prometheus/example";
  show([call({name: TOOL_NAME.HTTP_REQUEST, args: {url}, status: FAILED, outputHead: "first refusal"}),
    call({name: TOOL_NAME.HTTP_REQUEST, args: {url}, status: FAILED, outputHead: "second refusal", exitCode: 9})]);
  renderThread(); openGroup();
  const [first, second] = rows();
  expect(screen.queryByText(/refusal/)).toBeNull();
  expect(screen.getByRole("button", {name: /^Tool activity:/}).textContent).toBe("Worked · 2 steps");
  expect(command(first!).textContent).toContain("Tried making request");
  await userEvent.setup().click(command(second!));
  expect(second!.textContent).toContain("second refusal");
  const footer = second!.querySelector<HTMLElement>("[data-command-outcome]")!;
  expect(within(footer).getByText("Recovered", {exact: true})).toBeTruthy();
  expect(within(footer).getByText("(exit 9)", {exact: true})).toBeTruthy();
  expect(first!.textContent).not.toContain("first refusal");
  expect(command(first!).getAttribute("aria-expanded")).toBe("false");
});

it("does not show commands running while the model continues after their results", () => {
  show([call()], "received");
  renderThread();
  expect(screen.getByRole("button", {name: /^Tool activity:/}).textContent).toContain("Ran command");
  expect(screen.getByRole("button", {name: /^Tool activity:/}).hasAttribute("title")).toBe(false);
  openGroup();
  expect(rows()[0]!.getAttribute("data-state")).toBe("succeeded");
  expect(document.querySelector('[data-tool-shimmer="true"]')).toBeNull();
});

it.each([
  [call({status: INTERRUPTED}), "Interrupted"],
  [call({done: false, status: undefined, ms: null}), "Interrupted"],
  [call({status: undefined}), "Outcome unconfirmed"],
])("does not claim success for interrupted or unspecified outcomes %#", (tool, status) => {
  show([tool]); renderThread(); openGroup();
  fireEvent.click(command(rows()[0]!));
  expect(rows()[0]!.querySelector('[data-command-outcome]')?.textContent).toBe(status);
  expect(rows()[0]!.textContent).not.toContain("Success");
  expect(rows()[0]!.querySelector('[data-tool-shimmer="true"]')).toBeNull();
});

it("names unknown tools without inspecting arguments and shows recorded output literally", async () => {
  show([call({name: "custom_check", args: {internal_path: "/tmp/check.py"}, outputHead: "1309 tests passed; suite still running"})]);
  renderThread(); openGroup();
  expect(command(rows()[0]!).textContent).toContain("Used custom_check");
  expect(within(rows()[0]!).queryByText("Action · custom_check")).toBeNull();
  expect(screen.queryByText(/1309|\/tmp\/check/)).toBeNull();
  await userEvent.setup().click(command(rows()[0]!));
  expect(screen.getByText("Action · custom_check")).toBeTruthy();
  expect(screen.getByText(/1309 tests passed/)).toBeTruthy();
  expect(screen.queryByText(/suite completed|Steps completed/i)).toBeNull();
});

it("retains visible calls in a mixed group without internal memory activity", () => {
  show([call({name: TOOL_NAME.FILE_READ}), call({name: TOOL_NAME.MEMORY_RECALL}), ...Array.from({length: 6}, () => call())]);
  renderThread(); openGroup();
  expect(rows()).toHaveLength(7);
  expect(command(rows()[0]!).textContent).toContain("Read file");
  expect(command(rows()[1]!).textContent).toContain("Ran command");
  expect(document.querySelector(`[data-tool="${TOOL_NAME.MEMORY_RECALL}"]`)).toBeNull();
});

it.each([TOOL_NAME.MEMORY_RECALL, TOOL_NAME.MEMORY_STORE, TOOL_NAME.MEMORY_LIST, TOOL_NAME.MEMORY_FORGET])(
  "keeps %s out of both live and settled fleet conversations", name => {
    const tools = [call({name, args: {query: "Private memory query"}, outputHead: "Private memory result", done: false, status: undefined, ms: null})];
    show(tools, "received");
    const view = renderThread();
    expect(screen.getByRole("status", {name: "Working"})).toBeTruthy();
    expect(screen.queryByRole("button", {name: /^Tool activity:/})).toBeNull();
    expect(screen.queryByText(/Private memory/)).toBeNull();
    mockStream([ev({id: "progress-event", role: "user", actor: "operator", text: "Check performance", status: "processed",
      tools: tools.map(tool => ({...tool, done: true, status: SUCCEEDED, ms: 100})), reply: "The check is complete."})]);
    view.rerender(threadElement());
    expect(screen.getByText("The check is complete.")).toBeTruthy();
    expect(screen.queryByRole("button", {name: /^Tool activity:/})).toBeNull();
    expect(screen.queryByText(/Private memory/)).toBeNull();
  },
);
