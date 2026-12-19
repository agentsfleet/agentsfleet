import { ev, mockStream, renderThread as renderToolThread, threadElement } from "./fleet-thread/harness";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";

import { OUTPUT_CUT_LABEL } from "@/components/domain/activity/tools/FleetToolCallBody";
import { SHOW_ALL_LABEL, SHOW_LESS_LABEL } from "@/components/domain/shared/chat/InlineOutputToggle";
import { TOOL_CALLS_LABEL } from "@/components/domain/activity/tools/FleetToolCalls";
import { EMPTY_OUTPUT, OUTPUT_UNAVAILABLE } from "@/components/domain/activity/tools/copy/tool-call-copy";
import { TOOL_NAME } from "@/components/domain/activity/tools/presentation/tool-call-shape";
import type { LiveFrame, SavedToolCall } from "@/lib/api/turns";
import { FRAME_KIND } from "@/lib/api/turns-types";
import { applyLiveFrame } from "@/lib/streaming/fleet-stream-frames";
import { rowToTurn, type FleetTurn, type FleetTurnStatus, type FleetToolCall } from "@/lib/streaming/fleet-stream-row";
import { HEADERS } from "./fleet-tool-calls.fixtures";
import { TOOL_CALL_STATUS } from "@/lib/streaming/fleet-stream-tool-trace";
import { row } from "@/tests/helpers/fleet-stream-fixtures";

// Each call renders as a cell: a status bullet, a verb and its target,
// dim figures, and what came back under a rail. Rendered through the thread,
// so the parts the cells read are the ones the converter builds.

const NOW = 10_000;
const RUNNING_FOR_MS = 2_000;
const TICK_MS = 1_000;
const DONE_MS = 700;
const { SUCCEEDED, FAILED, INTERRUPTED } = TOOL_CALL_STATUS;
const RECEIVED: FleetTurnStatus = "received";
const PROCESSED: FleetTurnStatus = "processed";
const CALL_ID = "f1:0";
const SUCCESS = "text-success";
const FAILURE = "text-fleet-failure";

function renderThread() {
  const view = renderToolThread();
  for (const group of screen.queryAllByRole("button", {name: /^Tool activity:/})) fireEvent.click(group);
  for (const heading of document.querySelectorAll("[data-command-heading]")) {
    const button = heading.closest("button");
    if (button) fireEvent.click(button);
  }
  return view;
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
});

afterEach(() => {
  vi.useRealTimers();
});

function call(over: Partial<FleetToolCall> & { name: string }): FleetToolCall {
  return { startedAtMs: NOW - RUNNING_FOR_MS, ms: DONE_MS, done: true, status: SUCCEEDED, ...over };
}

function running(over: Partial<FleetToolCall> & { name: string }): FleetToolCall {
  return { startedAtMs: NOW - RUNNING_FOR_MS, ms: null, done: false, ...over };
}

function renderCalls(tools: FleetToolCall[], status: FleetTurnStatus = PROCESSED, extra: Parameters<typeof ev>[0] | object = {}) {
  mockStream([ev({ id: "evt_tools", role: "user", actor: "operator", text: "Go", status, tools, ...extra })]);
  return renderThread();
}

const cells = () => [...document.querySelectorAll<HTMLElement>("li[data-tool]")];
const headerOf = (cell: Element) => cell.querySelector("[data-command-heading]")?.textContent ?? "";
const bulletOf = (cell: Element) => cell.querySelector("[data-tool-bullet]")!;


describe("FleetThread — tool cells", () => {
  it("test_tool_row_reads_part_timing", () => {
    const working = ev({
      id: "evt_tools", role: "user", actor: "operator", text: "Look it up", status: RECEIVED,
      tools: [call({ name: "read_file", startedAtMs: NOW - 5_000 }), running({ name: "search_repo" })],
    });
    mockStream([working]);
    const view = renderThread();
    // Adjacent calls share one list.
    expect(screen.getAllByRole("list", { name: TOOL_CALLS_LABEL })).toHaveLength(1);
    const [done, live] = cells();
    expect(done?.getAttribute("data-done")).toBe("true");
    expect(done?.querySelector("[data-tool-duration]")?.textContent).toContain("Duration 700ms");
    expect(headerOf(done!)).not.toMatch(/\d+[ms]/);
    expect(live?.getAttribute("data-done")).toBeNull();
    expect(live?.querySelector("[data-tool-duration]")?.textContent).toContain("Elapsed 2.0s");
    act(() => {
      vi.advanceTimersByTime(TICK_MS);
    });
    expect(live?.querySelector("[data-tool-duration]")?.textContent).toContain("Elapsed 3.0s");
    // The ticking clock is hidden from assistive tech; a finished one is read.
    const clockOf = (cell: Element) => cell.querySelector(".tabular-nums")!;
    expect(clockOf(live!).getAttribute("aria-hidden")).toBe("true");
    expect(clockOf(done!).getAttribute("aria-hidden")).toBeNull();

    // The turn settles with the call never reported done: no clock claims it
    // runs, and the cell says it was cut off.
    mockStream([{ ...working, status: PROCESSED, reply: "Found it." }]);
    view.rerender(threadElement());
    const stranded = cells()[1]!;
    expect(headerOf(stranded)).toContain("Interrupted: using search_repo Interrupted");
  });

  it("test_tool_cell_names_verb_and_target", () => {
    renderCalls(HEADERS.map(([name, args]) => running({ name, args })), RECEIVED);
    expect(cells().map(headerOf)).toEqual(HEADERS.map(([, , running]) => `${running} Running`));
    cleanup();
    renderCalls(HEADERS.map(([name, args]) => call({ name, args })));
    expect(cells().map(headerOf)).toEqual(HEADERS.map(([, , , done]) => `${done} Success`));
  });

  it("test_unknown_tool_cell_calls_by_name", () => {
    renderCalls([running({ name: "fly_status", args: { app: "x" } })], RECEIVED);
    expect(headerOf(cells()[0]!)).toContain("Using fly_status Running");
    cleanup();
    renderCalls([call({ name: "fly_status", args: { app: "x" } }), call({ name: "fly_apps" })]);
    expect(headerOf(cells()[0]!)).toContain("Used fly_status Success");
    // No arguments: no parentheses, and no arguments disclosure.
    expect(headerOf(cells()[1]!)).toMatch(/^Used fly_apps Success$/);
    expect(within(cells()[1]!).queryByText("Details")).toBeNull();
    expect(within(cells()[0]!).getByRole("button", {name: "Recorded input"})).toBeTruthy();
  });

  it("test_tool_cell_bullet_follows_status", () => {
    const failed = call({ name: TOOL_NAME.HTTP_REQUEST, args: { url: "https://x" }, status: FAILED, outputHead: "denied" });
    renderCalls([
      call({ name: TOOL_NAME.FILE_WRITE }), failed, call({ name: TOOL_NAME.FILE_WRITE, status: INTERRUPTED }),
      call({ name: TOOL_NAME.FILE_WRITE, status: undefined }), running({ name: TOOL_NAME.FILE_WRITE }),
    ], RECEIVED);
    const [ok, bad, cut, unsaid, live] = cells();
    expect(bulletOf(ok!).getAttribute("class")).toContain("text-inherit");
    expect(bulletOf(bad!).getAttribute("class")).toContain(FAILURE);
    // A failure says so in words, never by colour alone.
    expect(headerOf(bad!)).toContain("Failed: making request GET https://x/ Failed");
    expect(bulletOf(cut!).getAttribute("class")).toContain("text-warning");
    expect(headerOf(cut!)).toContain("Interrupted");
    // An older runner's call settled without saying how: no colour claims success.
    expect(bulletOf(unsaid!).getAttribute("class")).not.toContain(SUCCESS);
    expect(bulletOf(unsaid!).getAttribute("class")).toContain("text-text-dim");
    expect(bulletOf(live!).getAttribute("data-tool-shimmer")).toBeNull();
    expect(bulletOf(live!).getAttribute("class")).toContain("text-info");
    expect(bulletOf(ok!).getAttribute("data-tool-shimmer")).toBeNull();
  });

  it("test_tool_cell_previews_three_rows", () => {
    const eight = Array.from({ length: 8 }, (_, index) => `line ${index + 1}`).join("\n");
    renderCalls([
      call({ name: TOOL_NAME.HTTP_REQUEST, callId: CALL_ID, outputHead: eight, outputLineCount: 8 }),
      call({ name: TOOL_NAME.FILE_WRITE, outputHead: "one\ntwo\nthree", outputLineCount: 4 }),
    ]);
    const [long, short] = cells();
    expect(long!.textContent).toContain("└line 1");
    expect(long!.textContent).toContain("line 3");
    expect(long!.textContent).not.toContain("line 4");
    expect(within(long!).getByText("+5 lines")).toBeTruthy();
    expect(within(long!).getByRole("button", { name: SHOW_ALL_LABEL })).toBeTruthy();
    // One line left out says so in the singular; with no call id there is
    // nothing to read it by, so no "show all".
    expect(within(short!).getByText("+1 line")).toBeTruthy();
    expect(within(short!).queryByRole("button", { name: SHOW_ALL_LABEL })).toBeNull();
  });

  it("test_tool_cell_names_empty_and_unknown_output", () => {
    renderCalls([
      call({ name: TOOL_NAME.FILE_WRITE, outputHead: "", outputLineCount: 0 }),
      call({ name: TOOL_NAME.FILE_WRITE, status: undefined }),
      call({ name: TOOL_NAME.FILE_WRITE, status: INTERRUPTED }),
    ]);
    const [empty, unsaid, cut] = cells();
    expect(empty!.textContent).toContain(`└${EMPTY_OUTPUT}`);
    expect(unsaid!.textContent).toContain(`└${OUTPUT_UNAVAILABLE}`);
    expect(cut!.textContent).toContain(`└${OUTPUT_UNAVAILABLE}`);
    // A running call shows no body yet.
    cleanup();
    renderCalls([running({ name: TOOL_NAME.FILE_WRITE })], RECEIVED);
    expect(cells()[0]!.textContent).not.toContain("└");
  });

  it("renders a confirmed subagent receipt without a full-read control if the call ID is absent", () => {
    renderCalls([call({name: TOOL_NAME.WAIT_AGENT, args: {target: 1}, outputHead: '{"status":"done","answer":"Verified"}'})]);
    const agent = within(cells()[0]!);
    expect(agent.getByText("Subagent 1 · Done")).toBeTruthy();
    expect(agent.getByText("Verified")).toBeTruthy();
    expect(agent.queryByRole("button", {name: SHOW_ALL_LABEL})).toBeNull();
  });

  it("shows a failed tool's recorded nonzero exit code", () => {
    renderCalls([
      call({name: TOOL_NAME.GIT, status: FAILED, exitCode: 2, outputHead: "Repository unavailable"}),
      call({name: TOOL_NAME.HTTP_REQUEST, status: FAILED, exitCode: 0, outputHead: "Status: 403 Forbidden\nDenied"}),
    ]);
    expect(within(cells()[0]!).getByText("(exit 2)")).toBeTruthy();
    expect(within(cells()[1]!).queryByText("(exit 0)")).toBeNull();
  });

  it("test_command_cell_renders_first_lines_and_exit_code", () => {
    const four = "echo one\necho two\necho three\necho four";
    renderCalls([
      call({ name: TOOL_NAME.RUN_COMMAND, args: { cmd: four }, status: FAILED, exitCode: 2, outputHead: "boom", outputLineCount: 1 }),
      call({ name: TOOL_NAME.SHELL, args: { command: "ls" }, exitCode: 0, outputHead: "a.md", outputLineCount: 1 }),
    ]);
    const [ran, shell] = cells();
    expect(headerOf(ran!)).toMatch(/^Failed: running command Failed$/);
    // The exit code says how it failed; "(failed)" would repeat it.
    expect(headerOf(ran!)).not.toContain("(failed)");
    expect(within(ran!).getByText("exit 2", { exact: true }).closest("[data-command-outcome]")?.className).toContain(FAILURE);
    expect(ran!.textContent).toContain("echo two");
    expect(within(ran!).getByText("boom")).toBeTruthy();
    expect(headerOf(shell!)).toMatch(/^Ran command Success$/);
    expect(headerOf(shell!)).not.toContain("exit");
  });

  it("test_edit_cell_renders_its_recorded_changes", () => {
    renderCalls([
      call({ name: TOOL_NAME.FILE_EDIT, args: { path: "/workspace/deploy.yaml", edits: [{ old_text: "a\nb", new_text: "a\nc\nd" }] },
        changes: [{ path: "deploy.yaml", added: 24, removed: 8 }] }),
      call({ name: TOOL_NAME.FILE_EDIT, args: { path: "big.md", edits: [{ old_text: "x".repeat(300), new_text: "y" }] }, callId: CALL_ID }),
    ]);
    const [edit, unrecorded] = cells();
    expect(headerOf(edit!)).toMatch(/^Edited file deploy.yaml Success$/);
    // The counts are the runner's, not the one-each-way the arguments would give.
    expect([...edit!.querySelectorAll("[data-changed-file]")].map((file) => file.textContent)).toEqual(["deploy.yaml"]);
    expect(edit!.textContent).toContain("deploy.yaml +24 −8");
    expect(edit!.textContent).toContain("deploy.yaml · Requested changes");
    expect(edit!.querySelectorAll("[data-diff=added]")).toHaveLength(2);
    // The changes are input; the returned output has its own empty state.
    expect(edit!.textContent).toContain(EMPTY_OUTPUT);
    // An edit the runner recorded no change for draws no lines and no counts.
    expect(headerOf(unrecorded!)).toMatch(/^Edited file big.md Success$/);
    expect(unrecorded!.querySelector("[data-diff], [data-changed-file]")).toBeNull();
  });

  it("copies the displayed preview or the complete output after expansion", async () => {
    vi.useRealTimers();
    const output = "first\nsecond\nthird\nfourth\nfinal diagnostic";
    const writeText = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue(undefined);
    vi.stubGlobal("fetch", vi.fn(async () => Response.json({arguments: {}, output, truncated: false})));
    try {
      renderCalls([call({name: TOOL_NAME.HTTP_REQUEST, args: {url: "https://x"}, callId: CALL_ID,
        outputHead: "first\nsecond\nthird\nfourth", outputTail: "final diagnostic", outputLineCount: 5})]);
      fireEvent.click(screen.getByRole("button", {name: "Copy output preview"}));
      await waitFor(() => expect(writeText).toHaveBeenNthCalledWith(1, "first\nsecond\nthird"));

      fireEvent.click(screen.getByRole("button", {name: SHOW_ALL_LABEL}));
      const copy = await screen.findByRole("button", {name: "Copy output"});
      expect(screen.queryByRole("button", {name: "Copy output preview"})).toBeNull();
      expect(screen.getByRole("region", {name: "Full tool output"}).querySelector("[data-terminal-panel]")).toBeNull();
      fireEvent.click(copy);
      await waitFor(() => expect(writeText).toHaveBeenNthCalledWith(2, output));
    } finally {
      writeText.mockRestore();
      vi.unstubAllGlobals();
    }
  });

  it("expands the full call in place and collapses it again", async () => {
    vi.useRealTimers();
    // The inline reader's own test covers its responses.
    vi.stubGlobal("fetch", vi.fn(() => new Promise<Response>(() => {})));
    try {
      const view = renderCalls([call({ name: TOOL_NAME.HTTP_REQUEST, args: { url: "https://x" }, callId: CALL_ID, outputHead: "1\n2\n3\n4", outputLineCount: 4 })]);
      fireEvent.click(screen.getByRole("button", { name: SHOW_ALL_LABEL }));
      expect(await screen.findByRole("region", {name: "Full tool output"})).toBeTruthy();
      expect(screen.queryByRole("dialog")).toBeNull();
      fireEvent.click(screen.getByRole("button", {name: SHOW_LESS_LABEL}));
      expect(screen.queryByRole("region", {name: "Full tool output"})).toBeNull();
      // Opened on one call, it closes rather than read another the saved trace puts in its row.
      fireEvent.click(screen.getByRole("button", { name: SHOW_ALL_LABEL }));
      mockStream([ev({ id: "evt_tools", role: "user", actor: "operator", text: "Go", status: PROCESSED, tools: [call({ name: TOOL_NAME.HTTP_REQUEST, args: { url: "https://y" }, callId: "f1:9", outputHead: "1\n2\n3\n4", outputLineCount: 4 })] })]);
      view.rerender(threadElement());
      expect(screen.queryByRole("region", {name: "Full tool output"})).toBeNull();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("should not reopen show all by itself when its turn runs and settles again", async () => {
    vi.useRealTimers();
    vi.stubGlobal("fetch", vi.fn(() => new Promise<Response>(() => {})));
    try {
      const tool = call({ name: TOOL_NAME.HTTP_REQUEST, args: { url: "https://x" }, callId: CALL_ID, outputHead: "1\n2\n3\n4", outputLineCount: 4 });
      const turn = (status: FleetTurnStatus) => ev({ id: "evt_tools", role: "user", actor: "operator", text: "Go", status, tools: [tool] });
      const view = renderCalls([tool]);
      fireEvent.click(screen.getByRole("button", { name: SHOW_ALL_LABEL }));
      expect(await screen.findByRole("region", {name: "Full tool output"})).toBeTruthy();
      mockStream([turn(RECEIVED)]);
      view.rerender(threadElement());
      expect(screen.queryByRole("region", {name: "Full tool output"})).toBeNull();
      mockStream([turn(PROCESSED)]);
      view.rerender(threadElement());
      expect(screen.queryByRole("region", {name: "Full tool output"})).toBeNull();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("test_reload_shows_saved_tool_rows", () => {
    // One turn's calls, as the runner saved them at settle.
    const saved: SavedToolCall[] = [
      { call_id: "f1:0", name: TOOL_NAME.FILE_READ, arguments: { path: "/workspace/a.md" }, status: SUCCEEDED, output_head: "# A", output_line_count: 1, duration_ms: DONE_MS },
      { call_id: "f1:1", name: TOOL_NAME.HTTP_REQUEST, arguments: { method: "POST", url: "https://x" }, status: FAILED, output_head: "denied", output_line_count: 1, duration_ms: DONE_MS },
      { call_id: "f1:2", name: TOOL_NAME.FILE_EDIT, arguments: { path: "d.yaml", edits: [{ old_text: "a\nb", new_text: "a\nc" }] }, status: SUCCEEDED, duration_ms: DONE_MS },
    ];
    const settled = { turn_id: "evt_reload", actor: "steer:user_abc", status: PROCESSED, response_text: "Done." };
    // Live: the same calls frame by frame through the reducer, then the turn settles.
    let live: FleetTurn[] = [{ ...rowToTurn(row({ ...settled, status: RECEIVED })), role: "user" }];
    for (const savedCall of saved) {
      const { call_id, name, arguments: args, duration_ms, ...outcome } = savedCall;
      const frames: LiveFrame[] = [
        { kind: FRAME_KIND.TOOL_CALL_STARTED, turn_id: settled.turn_id, name, call_id, args_redacted: args },
        { kind: FRAME_KIND.TOOL_CALL_COMPLETED, turn_id: settled.turn_id, name, call_id, ms: duration_ms, ...outcome },
      ];
      for (const frame of frames) live = applyLiveFrame(live, frame, NOW);
    }
    live = live.map((turn) => ({ ...turn, status: PROCESSED }));
    // Reloaded: the saved row the server reads, mapped the way the page maps it.
    const reloaded: FleetTurn = { ...rowToTurn(row({ ...settled, tool_calls: { calls: saved } })), role: "user" };

    const toolRegion = () => [...document.querySelectorAll("li[data-tool]")].map((cell) => cell.textContent);
    mockStream(live);
    renderThread();
    const liveCells = toolRegion();
    cleanup();
    mockStream([reloaded]);
    renderThread();
    // Pin test: the reloaded turn reads exactly as it did live.
    expect(toolRegion()).toEqual(liveCells);
    expect(liveCells).toHaveLength(3);
    expect(liveCells[1]).toContain("Failed: making request POST https://x/ Failed");
    expect(liveCells[1]).toContain("Recorded input");
    expect(liveCells[1]).not.toContain('"method"');
    fireEvent.click(within(cells()[1]!).getByRole("button", {name: "Recorded input"}));
    expect(cells()[1]!.textContent).toContain('"method": "POST"');
  });

  it("test_cells_claim_only_what_they_hold", () => {
    const long = call({ name: TOOL_NAME.HTTP_REQUEST, args: { url: "https://x" }, callId: CALL_ID, outputHead: "1\n2\n3\n4", outputLineCount: 4 });
    renderCalls([long], RECEIVED);
    // The call finished but its turn runs on: its full record is not posted yet.
    expect(within(cells()[0]!).getByText("+1 line")).toBeTruthy();
    expect(within(cells()[0]!).queryByRole("button", { name: SHOW_ALL_LABEL })).toBeNull();
    cleanup();
    renderCalls([long]);
    expect(within(cells()[0]!).getByRole("button", { name: SHOW_ALL_LABEL })).toBeTruthy();
    cleanup();
    // Output the runner kept only the edges of says it continues, with show all.
    renderCalls([call({ name: TOOL_NAME.HTTP_REQUEST, args: { url: "https://x" }, callId: CALL_ID, outputHead: "{\"items\":[", outputTail: "]}", outputLineCount: 1 })]);
    const [cell] = cells();
    expect(cell!.textContent).toContain(OUTPUT_CUT_LABEL);
    expect(within(cell!).getByRole("button", { name: SHOW_ALL_LABEL })).toBeTruthy();
    cleanup();
    // Arguments the runner dropped are never invented.
    renderCalls([call({ name: TOOL_NAME.HTTP_REQUEST }), call({ name: TOOL_NAME.FILE_WRITE })]);
    const [request, write] = cells();
    expect(within(request!).queryByRole("heading", {name: "Input"})).toBeNull();
    expect(headerOf(request!)).not.toContain("GET");
    expect(within(write!).queryByRole("heading", {name: "Input"})).toBeNull();
    cleanup();
    // Text the runner may have cut at its leaf cap ends in a mark.
    const cutUrl = `https://x/${"a".repeat(260)}`;
    renderCalls([call({ name: TOOL_NAME.HTTP_REQUEST, args: { url: cutUrl } })]);
    fireEvent.click(within(cells()[0]!).getByRole("button", {name: "Recorded input"}));
    expect(cells()[0]!.textContent).toContain(cutUrl);
  });

  it("test_failed_edit_shows_its_error", () => {
    renderCalls([call({ name: TOOL_NAME.FILE_EDIT, status: FAILED, args: { path: "d.yaml", edits: [{ old_text: "a", new_text: "b" }] }, outputHead: "old_text not found", outputLineCount: 1 })]);
    const [edit] = cells();
    // What it tried stays visible as requested lines; it changed nothing, so it counts nothing.
    expect(edit!.querySelectorAll("[data-diff]")).toHaveLength(2);
    expect(edit!.querySelector("[data-changed-file]")).toBeNull();
    expect(edit!.textContent).not.toMatch(/\+\d+ −\d+/);
    expect(edit!.textContent).toContain("└old_text not found");
    expect(headerOf(edit!)).toContain("Failed");
  });

  it("test_tool_output_is_literal_text", () => {
    const hostile = "**bold** <img src=x onerror=alert(1)>";
    renderCalls([call({ name: TOOL_NAME.HTTP_REQUEST, args: { url: "https://x" }, outputHead: hostile, outputLineCount: 1 })]);
    const [cell] = cells();
    expect(cell!.textContent).toContain(hostile);
    expect(cell!.querySelector("img, strong")).toBeNull();
  });

  it("test_omitted_calls_render_count", () => {
    renderCalls([call({ name: TOOL_NAME.FILE_WRITE })], PROCESSED, { omittedCallCount: 4 });
    expect(screen.getByText("4 more calls not recorded")).toBeTruthy();
    cleanup();
    renderCalls([call({ name: TOOL_NAME.FILE_WRITE })], PROCESSED, { omittedCallCount: 1 });
    expect(screen.getByText("1 more call not recorded")).toBeTruthy();
    cleanup();
    renderCalls([call({ name: TOOL_NAME.FILE_WRITE })]);
    expect(screen.queryByText(/more calls? not recorded/)).toBeNull();
  });
});
