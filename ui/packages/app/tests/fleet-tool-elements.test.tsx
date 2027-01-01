import type { FleetToolCall, FleetTurnStatus } from "@/lib/streaming/fleet-stream-row";
import { expect, it, vi, afterEach } from "vitest";
import { fireEvent, screen, within } from "@testing-library/react";
import { TOOL_CALL_STATUS, type ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import { ev, mockStream, renderThread } from "./fleet-thread/harness";
import * as toolCopy from "@/components/domain/activity/tools/copy/tool-call-copy";
import { leftRunning } from "./helpers/background-process";
import offeredTools from "../../../../rustd/crates/runner/afr_agent/tests/golden/offered_tools.json";
import { privateToolNames } from "../../../../tests/fixtures/fleet-tool-cases";
afterEach(() => {vi.unstubAllGlobals(); vi.restoreAllMocks();});

it("keeps commands, reads, edits and a new tool readable inside one reply", () => {
  const {container} = renderTools([
    {name: "run_command", args: {command_line: "printf ready\nprintf checked"}, status: TOOL_CALL_STATUS.FAILED, outputHead: "permission denied", exitCode: 2},
    {name: "file_read", args: {path: "/workspace/app.ts"}, outputHead: "export const ready = true;"},
    {name: "file_edit", args: {path: "/workspace/app.ts", edits: [{old_text: "ready = false", new_text: "ready = true"}]},
      changes: [{path: "app.ts", added: 1, removed: 1}]},
    {name: "custom_release_report", args: {release: "秋"}, outputHead: "Release report recorded"},
  ]);
  const command = screen.getByLabelText("Command result");
  expect(command.querySelector("code")?.textContent).toBe("printf ready\nprintf checked");
  expect(screen.getByText("permission denied")).toBeTruthy();
  expect(screen.getByText("export const ready = true;")).toBeTruthy();
  const edit = container.querySelector('[data-tool="file_edit"]');
  expect(edit?.querySelector("[data-changed-file]")?.textContent).toBe("app.ts");
  expect(edit?.textContent).toContain("app.ts +1 −1");
  expect(screen.getByText("Release report recorded")).toBeTruthy();
  expect(container.textContent).not.toMatch(/not supported|unsupported/i);
  const failed = container.querySelector('[data-tool="run_command"]');
  expect(failed?.getAttribute("data-state")).toBe("recovered");
  expect(failed?.textContent).toContain("exit 2");
});

it("announces the number of lines actually added and removed by a completed edit", () => {
  // The counts are the runner's recorded changes, never worked out from the arguments.
  renderTools([{name: "file_edit", args: {path: "list.txt", edits: [{old_text: "first\nsecond", new_text: "one\ntwo\nthree"}]},
    changes: [{path: "list.txt", added: 3, removed: 2}]}]);
  expect(screen.getByLabelText("3 additions, 2 deletions")).toBeTruthy();
});

it("uses the runner’s deletion count in a confirmed patch header", () => {
  renderTools([{name: "apply_patch", args: {patch: "*** Begin Patch\n*** Delete File: retired.txt\n*** End Patch"},
    outputHead: "Success. Updated the following files:\nD retired.txt\n+0 −17"}]);
  expect(screen.getByLabelText("0 additions, 17 deletions")).toBeTruthy();
});

it.each(["constructor", "toString", "hasOwnProperty", "__proto__"])("uses the generic tool view for %s", name => {
  const {container} = renderTools([{name, args: {message: "recorded input"}, status: TOOL_CALL_STATUS.INTERRUPTED, outputHead: "run interrupted"}]);
  const cell = container.querySelector('[data-tool]');
  expect(cell?.getAttribute("data-state")).toBe("interrupted");
  expect(cell?.textContent).toContain(name);
  expect(screen.getByRole("button", {name: "Recorded input"})).toBeTruthy();
  expect(screen.getByText("run interrupted")).toBeTruthy();
  expect(cell?.textContent).not.toContain("Success");
});

it("renders command and output markup as code and text without executing it", () => {
  const {container} = renderTools([{name: "shell", args: {command: "<script>do-not-run</script>"}, outputHead: "<img src=x onerror=do-not-run>"}]);
  expect(screen.getByLabelText("Command result").textContent).toContain("<script>do-not-run</script>");
  expect(screen.getByText("<img src=x onerror=do-not-run>")).toBeTruthy();
  expect(container.querySelector("script, img")).toBeNull();
});

it("does not claim success when the runner returns no outcome status", () => {
  const {container} = renderTools([{name: "file_edit", args: {path: "a.ts", edits: [{old_text: "old", new_text: "new"}]}, status: undefined}]);
  const cell = container.querySelector('[data-tool="file_edit"]');
  expect(cell?.getAttribute("data-state")).toBe("settled");
  expect(cell?.textContent).not.toContain("Success");
  expect(screen.getByText("a.ts · Requested changes")).toBeTruthy();
  expect(cell?.querySelector('[data-diff="added"]')?.textContent).toContain("new");
  // No change recorded: the requested lines show, but no counts worked out of the arguments.
  expect(cell?.textContent).not.toMatch(/\+\d+ −\d+/);
});

it("keeps an unfinished command unconfirmed while its output is still arriving", () => {
  const {container} = renderTools([{name: "run_command", args: {command_line: "run-checks"}, done: false, status: undefined, ms: undefined, outputHead: "Checking"}], "received");
  const cell = container.querySelector('[data-tool="run_command"]');
  expect(cell?.getAttribute("data-state")).toBe("running");
  expect(screen.getByLabelText("Command result").textContent).toContain("run-checks");
  expect(cell?.textContent).not.toContain("Success");
});

it.each([
  {outputHead: leftRunning(12), exitCode: undefined, state: "settled"},
  {outputHead: "Process failed", exitCode: 1, state: "recovered"},
])("keeps a successful tool call distinct from the command outcome: $state", ({outputHead, exitCode, state}) => {
  const {container} = renderTools([{name: "run_command", args: {command_line: "build"}, status: TOOL_CALL_STATUS.SUCCEEDED, outputHead, exitCode}]);
  expect(container.querySelector('[data-tool="run_command"]')?.getAttribute("data-state")).toBe(state);
  expect(screen.queryByText("Succeeded")).toBeNull();
});

it("shows a command left running as started, with its session and without the runner's advice", () => {
  const {container} = renderTools([{name: "run_command", args: {command_line: "bun run dev"}, outputHead: `Ready\n${leftRunning(12)}`}]);
  const cell = container.querySelector('[data-tool="run_command"]');
  expect(cell?.querySelector("[data-command-heading]")?.textContent).toContain("Started command");
  expect(within(screen.getByLabelText("Command result")).getByText("Process running when recorded · session 12")).toBeTruthy();
  expect(cell?.textContent).not.toContain("ProcessEvent");
});

it("shows the recorded command outcome when the call opens even if its arguments were omitted", () => {
  mockStream([ev({id: "receipt", role: "user", actor: "operator", text: "Run the check", status: "processed",
    tools: [{name: "run_command", callId: "check", startedAtMs: 1000, ms: 10, done: true, status: TOOL_CALL_STATUS.SUCCEEDED,
      exitCode: 0, outputHead: "status=checked"}]})]);
  renderThread();
  expect(screen.queryByLabelText("Command result")).toBeNull();
  fireEvent.click(screen.getByRole("button", {name: /^Tool activity:/}));
  expect(screen.queryByLabelText("Command result")).toBeNull();
  fireEvent.click(within(screen.getByRole("list", {name: "Tool activity"})).getByRole("button", {name: /Ran command/}));
  const result = screen.getByLabelText("Command result");
  expect(within(result).getByText("exit 0")).toBeTruthy();
  expect(within(result).getByText("status=checked")).toBeTruthy();
  expect(result.querySelector("code")).toBeNull();
  expect(screen.queryByRole("heading", {name: "Input"})).toBeNull();
});

it("expands and collapses truncated command output in its original panel", async () => {
  vi.stubGlobal("fetch", vi.fn(async () => Response.json({call_id: "call-0", arguments: {command_line: "run-checks"}, truncated_arguments: false,
    output: "Full command output", output_line_count: 15, truncated: false})));
  renderTools([{name: "run_command", args: {command_line: "run-checks"}, outputHead: "one\ntwo\nthree", outputLineCount: 15}]);
  const command = screen.getByLabelText("Command result");
  expect(command.textContent).toContain("+12 lines");
  const panel = command.querySelector('[data-slot="terminal-block"]');
  fireEvent.click(within(command).getByRole("button", {name: "Show all"}));
  expect((await screen.findByText("Full command output")).closest('[data-slot="terminal-block"]')).toBe(panel);
  expect(screen.queryByRole("dialog")).toBeNull();
  fireEvent.click(within(command).getByRole("button", {name: "Show less"}));
  expect(within(command).getByText("one")).toBeTruthy();
});

function mockCallDetail(args: ToolArgs, output: string) {
  const read = vi.fn(async () => Response.json({arguments: args, output}));
  vi.stubGlobal("fetch", async (path: string) => path.endsWith("/items/call-0") ? read() : Response.json({items: [], next_cursor: null}));
  return read;
}

it("reads a clipped command on demand even when all its output fits", async () => {
  const command = "echo " + "x".repeat(300) + " && echo finished";
  const read = mockCallDetail({command_line: command}, "Done");
  renderTools([{name: "run_command", args: {command_line: command.slice(0, 253) + "…"}, outputHead: "Done", outputLineCount: 1, exitCode: 0}]);
  const result = within(screen.getByLabelText("Command result"));
  expect(read).not.toHaveBeenCalled();
  expect(result.queryByText(/echo finished/)).toBeNull();
  fireEvent.click(result.getByRole("button", {name: "Show all"}));
  fireEvent.click(await result.findByRole("button", {name: "Details"}));
  expect(result.getByText(/echo finished/)).toBeTruthy();
  expect(read).toHaveBeenCalledOnce();
  fireEvent.click(result.getByRole("button", {name: "Show less"}));
  expect(result.queryByText(/echo finished/)).toBeNull();
});

it("reads a clipped replacement as a whole diff even when the edit printed nothing", async () => {
  const before = "x".repeat(300) + " old ending";
  const args = {path: "notes.md", edits: [{old_text: before, new_text: "new ending"}]};
  const read = mockCallDetail(args, "");
  const {container} = renderTools([{name: "file_edit", args: {path: args.path, edits: [
    {old_text: before.slice(0, 253) + "…", new_text: "new ending"},
  ]}, outputLineCount: 0}]);
  expect(container.querySelector("[data-diff]")).toBeNull();
  expect(read).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", {name: "Show all"}));
  expect(await screen.findByText(/old ending/)).toBeTruthy();
  expect(container.querySelector('[data-diff="added"]')?.textContent).toContain("new ending");
  expect(read).toHaveBeenCalledOnce();
});

it("prepares only the patch whose details the operator opens", () => {
  const diffs = vi.spyOn(toolCopy, "cellDiff");
  mockStream([ev({id: "patches", role: "user", actor: "operator", text: "Make the updates",
    status: "processed", tools: Array.from({length: 100}, (_, index) => ({
      name: "apply_patch", args: {patch: `*** Begin Patch\n*** Add File: notes-${index}.txt\n+note-${index}\n*** End Patch`},
      callId: `edit-${index}`, done: true, startedAtMs: 0, ms: 1, status: TOOL_CALL_STATUS.SUCCEEDED,
    }))})]);
  renderThread();
  expect(diffs).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", {name: /^Tool activity:/}));
  const rows = within(screen.getByRole("list", {name: "Tool activity"})).getAllByRole("button", {expanded: false});
  expect(rows).toHaveLength(100);
  expect(diffs).not.toHaveBeenCalled();
  const patch = rows[9];
  if (!patch) throw new Error("Expected the tenth patch");
  fireEvent.click(patch);
  expect(diffs).toHaveBeenCalledTimes(1);
  expect(screen.getByText("note-9", {exact: true})).toBeTruthy();
});

it("shows only extra input fields alongside a command panel", () => {
  renderTools([
    {name: "run_command", args: {command_line: "check-suites\ncheck-types\ncheck-format\ncheck-build", wait_ms_before_async: 1200}, exitCode: 0},
    {name: "trigger_list", args: {}, outputHead: "No triggers"},
  ]);
  expect(screen.getByText("Command options")).toBeTruthy();
  expect(screen.getByLabelText("Command result").querySelector("code")?.textContent).toBe("check-suites\ncheck-types\ncheck-format\ncheck-build");
  expect(screen.getByText(/"wait_ms_before_async": 1200/).textContent).not.toContain("check-suites");
  expect(screen.queryByRole("heading", {name: "Input"})).toBeNull();
  expect(screen.queryByText("Succeeded")).toBeNull();
});

it("does not turn a malformed command argument into a command", () => {
  renderTools([{name: "run_command", args: {command_line: 0}, exitCode: 2, outputHead: "Invalid command"}]);
  expect(screen.getByLabelText("Command result").querySelector("code")).toBeNull();
  expect(screen.getByText(/"command_line": 0/)).toBeTruthy();
});

it("keeps a failed progress-post receipt beside the fleet's completed reply", () => {
  const {container} = renderTools([{name: "message", args: {text: "Checks complete"}, status: TOOL_CALL_STATUS.FAILED,
    outputHead: "[UZ-RUN-019] message_no_channel"}]);
  const cell = container.querySelector('[data-tool="message"]')!;
  expect(cell.getAttribute("data-state")).toBe("recovered");
  expect(cell.textContent).toContain("Tried posting progress");
  expect(cell.textContent).toContain("[UZ-RUN-019] message_no_channel");
  expect(screen.getByText("Recorded results.")).toBeTruthy();
});

it("distinguishes a successful status poll from the process outcome", () => {
  const {container} = renderTools([
    {name: "manage_process", args: {action: "status", process_id: 7}, outputHead: '{"process_id":7,"status":"running","output_tail":"Testing"}'},
    {name: "manage_process", args: {action: "status", process_id: 7}, outputHead: '{"process_id":7,"status":"exited","exit_code":9}', exitCode: 9},
    {name: "manage_process", args: {action: "send_input", process_id: 8, input: "y"}, outputHead: "Sent 1 bytes to process 8"},
    {name: "manage_process", args: {action: "kill", process_id: 8}, outputHead: "Killed process 8"},
  ]);
  const cells = Array.from(container.querySelectorAll("li[data-tool]"));
  expect(cells.map(cell => cell.getAttribute("data-state"))).toEqual(["settled", "recovered", "succeeded", "succeeded"]);
  expect(cells.map(cell => cell.querySelector("[data-command-outcome]")?.textContent)).toEqual([
    "Process running when recorded · session 7", "Recovered (exit 9)", undefined, undefined,
  ]);
  expect(cells[1]?.textContent).toContain("Checked background job");
  // A whole status shows what the process printed, not the JSON that carried it.
  expect(cells[0]?.textContent).toContain("Testing");
  expect(cells[0]?.textContent).not.toContain("output_tail");
  expect(cells[2]?.textContent).toContain("Sent input to background job");
  expect(cells[3]?.textContent).toContain("Stopped background job");
});

it("says what each schedule call did, when a new one fires, and leaves its raw response available", () => {
  const fireAt = "2026-12-14T09:00:00Z";
  const {container} = renderTools([
    {name: "schedule", args: {cron_expression: "0 9 * * 1", timezone: "UTC", prompt: "Review issue 7"},
      outputHead: JSON.stringify({timer_id: "wake", fire_at: fireAt})},
    {name: "schedule", args: {action: "list"}, outputHead: '{"items":[]}'},
    {name: "schedule", args: {action: "cancel", timer_id: "wake"}, outputHead: "done"},
  ]);
  const cells = Array.from(container.querySelectorAll<HTMLElement>("li[data-tool]"));
  expect(cells.map(cell => cell.querySelector("[data-command-heading]")?.textContent)).toEqual([
    "Scheduled a follow-up Review issue 7 Success", "Listed schedules Success", "Removed schedule wake Success",
  ]);
  const created = within(cells[0]!);
  expect(created.getByText(/^Next run/).querySelector("time")?.dateTime).toBe(new Date(fireAt).toISOString());
  expect(created.queryByText(/"timer_id":/)).toBeNull();
  fireEvent.click(created.getByRole("button", {name: "Recorded output"}));
  expect(created.getByText(/"timer_id":/).textContent).toContain('"fire_at": "' + fireAt + '"');
});

it("uses only a successful web tool's recorded sources for links in the tool result", () => {
  const sources = [{title: "Guide", url: "https://example.org/guide"}, {url: "https://example.org/?key=private"}, {url: "javascript:void(0)"}];
  const {container} = renderTools([
    {name: "web_search", args: {query: "guide"}, sources},
    {name: "web_fetch", args: {url: sources[0]!.url}, sources: [], outputHead: "Kept text"},
    {name: "web_fetch", sources: [{url: "https://example.org/body"}], outputHead: "Fetched text"},
    {name: "web_search", status: TOOL_CALL_STATUS.FAILED, sources},
    {name: "shell", sources, outputHead: "https://example.org/payload"},
  ]);
  const links = Array.from(container.querySelectorAll("li[data-tool] a"));
  expect(links.map(link => [link.textContent, link.getAttribute("href")])).toEqual([["Guide", sources[0]!.url], ["https://example.org/body", "https://example.org/body"]]);
  expect(container.querySelector("li[data-tool]")?.textContent).not.toContain("(no output)");
  expect(container.querySelectorAll("li[data-tool]")[2]?.textContent).toContain("Fetched text");
  expect(container.querySelector("li[data-tool]")?.textContent).not.toContain("key=private");
});

function renderTools(tools: (Partial<FleetToolCall> & {name: string})[], status: FleetTurnStatus = "processed") {
  mockStream([ev({id: "outcomes", role: "user", actor: "operator", text: "Review release", reply: "Recorded results.", status,
    tools: tools.map((tool, index) => ({startedAtMs: 1000, ms: 10, done: true, status: TOOL_CALL_STATUS.SUCCEEDED, callId: `call-${index}`, ...tool})),
  })]);
  const view = renderThread();
  fireEvent.click(screen.getByRole("button", {name: /^Tool activity:/}));
  const list = screen.getByRole("list", {name: "Tool activity"});
  for (const button of within(list).getAllByRole("button", {expanded: false})) fireEvent.click(button);
  return view;
}

it("lets the reader recover clipped task input beside a one-line receipt", async () => {
  const text = "Read the notes. ".repeat(20) + "Check the final item.";
  const read = mockCallDetail({text}, "Delivered");
  renderTools([{name: "task_input", args: {text: text.slice(0, 253) + "…"}, outputHead: "Delivered", outputLineCount: 1}]);
  fireEvent.click(screen.getByRole("button", {name: "Recorded input"}));
  expect(screen.queryByText(/Check the final item/)).toBeNull();
  expect(read).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", {name: "Show all"}));
  const full = within(await screen.findByRole("region", {name: "Full tool output"}));
  fireEvent.click(await full.findByRole("button", {name: "Details"}));
  expect(full.getByText(/Check the final item/)).toBeTruthy();
  expect(read).toHaveBeenCalledOnce();
});

it.each(["task_input", "message"])("reads %s input omitted entirely from a short receipt", async name => {
  const text = "Here are the release notes.";
  const read = mockCallDetail({text}, "Delivered");
  renderTools([{name, outputHead: "Delivered", outputLineCount: 1}]);
  expect(read).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", {name: "Show all"}));
  const full = within(await screen.findByRole("region", {name: "Full tool output"}));
  fireEvent.click(await full.findByRole("button", {name: "Details"}));
  expect(full.getByText(/Here are the release notes/)).toBeTruthy();
  expect(read).toHaveBeenCalledOnce();
});

it("recovers all task instructions on demand when the statements exceed the trace budget", async () => {
  const statements = Array.from({length: 12}, (_, i) => ({
    id: `region-${i}`, question: `Is the release healthy in region ${i}?`,
    yes: "The status page shows all services passing after the rollout.",
    no: "One or more services are unavailable or reporting errors.",
  }));
  const args = {title: "Check release", objective: "Verify every region.", target: {kind: "api_only"}, statements};
  const output = "Started task 0199a801-1000-7000-8000-0000000000a0. Its first run follows this one, and it is judged done against its statements; this run goes on as before.";
  const read = mockCallDetail(args, output);
  renderTools([{name: "task_start", args: {}, outputHead: output, outputLineCount: 1}]);
  expect(screen.getByText(output)).toBeTruthy();
  expect(read).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", {name: "Show all"}));
  const full = within(await screen.findByRole("region", {name: "Full tool output"}));
  fireEvent.click(await full.findByRole("button", {name: "Details"}));
  expect(full.getByText(/Verify every region/).textContent).toBe(JSON.stringify(args, null, 2));
  expect(read).toHaveBeenCalledOnce();
});

it("offers a full read for omitted required inputs, excluding optional, private and redacted calls", () => {
  const calls: {name: string; args?: ToolArgs}[] = [
    ...offeredTools.map(({name}) => ({name})),
    {name: "propose_change"},
    {name: "custom_tool"},
    {name: "browser_open", args: {url: null}},
    {name: "notify", args: {message: "«secret:DEPLOY»"}},
    {name: "file_read", args: {path: "release.md"}},
  ];
  renderTools(calls.map(call => ({...call, outputHead: "Done", outputLineCount: 1})));
  // A schedule defaults to create, which requires a prompt even though list and cancel do not.
  const required = offeredTools.filter(({name, parameters}) => !privateToolNames.includes(name) && (
    parameters.required?.length || parameters.oneOf?.every(choice => choice.required.length) || name === "schedule"
  ));
  const toggles = screen.getAllByRole("button", {name: "Show all"});
  // The publishing task alone adds propose_change, which requires a validation command.
  const expandableTools = toggles.map(toggle => toggle.closest("li[data-tool]")?.getAttribute("data-tool"));
  expect(expandableTools).toEqual([...required.map(tool => tool.name), "propose_change"]);
});
