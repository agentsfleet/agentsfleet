import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

import { FleetScopeProvider } from "@/components/domain/conversation/stream/FleetScope";
import {
  ARGS_NOT_KEPT_NOTE,
  FleetToolOutput,
  LOADING_LABEL,
  NOT_KEPT_NOTE,
  OUTPUT_CUT_NOTE,
  READ_FAILED_NOTE,
} from "./FleetToolOutput";
import { TOOL_NAME } from "./presentation/tool-call-shape";
import { ToolCallContent } from "./FleetToolCallContent";
import type { ToolResult } from "../replies/fleetReplyMessage";
import { TOOL_CALL_STATUS } from "@/lib/streaming/fleet-stream-tool-trace";

const SCOPE = { workspaceId: "ws_1", fleetId: "flt_1" };
const TURN_ID = "evt_1";
const CALL_ID = "f1:3";
const HTTP_NOT_FOUND = 404;
const HTTP_ERROR = 500;
const TIMER_CREATED = {timer_id: "0199a0b0-0000-7000-8000-0000000000aa", fire_at: "2026-12-14T09:00:00Z"};
const SAVED: ToolResult = {
  status: TOOL_CALL_STATUS.SUCCEEDED,
  outputHead: "line 1\nline 2\n",
  outputTail: "line 223\nline 224\n",
  outputLineCount: 224,
  callId: CALL_ID,
};

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

function stubRead(status: number, body: unknown = {}) {
  const fetchMock = vi.fn(async () => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } }));
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
}

function renderOutput(over: { name?: string; outcome?: ToolResult; embedded?: boolean } = {}) {
  return render(
    <FleetToolOutput
      scope={SCOPE}
      turnId={TURN_ID}
      callId={CALL_ID}
      name={over.name ?? TOOL_NAME.HTTP_REQUEST}
      outcome={over.outcome ?? SAVED}
      embedded={over.embedded}
    />,
  );
}

const numbers = () => [...document.querySelectorAll("[data-line-number]")].map((cell) => cell.getAttribute("data-line-number"));

describe("FleetToolOutput", () => {
  it("shows a full status as the lines the process printed, and so does one whose full output was not kept", async () => {
    const answer = JSON.stringify({process_id: 7, status: "running", command_line: "bun run dev", output_tail: "Ready\nListening"});
    stubRead(200, {arguments: {action: "status", process_id: 7}, output: answer});
    const view = renderOutput({name: TOOL_NAME.MANAGE_PROCESS});
    expect(await screen.findByText("Listening")).toBeTruthy();
    expect(numbers()).toEqual(["1", "2"]);
    expect(screen.queryByText(/output_tail/)).toBeNull();
    view.unmount();
    stubRead(HTTP_NOT_FOUND);
    renderOutput({name: TOOL_NAME.MANAGE_PROCESS, outcome: {status: TOOL_CALL_STATUS.SUCCEEDED, outputHead: answer, outputLineCount: 1, callId: CALL_ID}});
    expect(await screen.findByText(NOT_KEPT_NOTE)).toBeTruthy();
    expect(numbers()).toEqual(["1", "2"]);
  });

  it("reads a clipped schedule prompt on demand and keeps the next run beside a single receipt", async () => {
    const prompt = "Investigate deployment. ".repeat(14) + "Then notify release owners using «secret:DEPLOY».";
    const args = {duration_seconds: 120, prompt: prompt.slice(0, 253) + "…"};
    const output = JSON.stringify(TIMER_CREATED);
    const read = stubRead(200, {arguments: {...args, prompt}, output});
    const outcome = {status: TOOL_CALL_STATUS.SUCCEEDED, callId: CALL_ID, outputHead: output, outputLineCount: 1};
    render(<FleetScopeProvider {...SCOPE}>
      <ToolCallContent kind="schedule" name={TOOL_NAME.SCHEDULE} args={args} argsText={JSON.stringify(args)}
        outcome={outcome} state={outcome.status} settled turnId={TURN_ID} />
    </FleetScopeProvider>);
    fireEvent.click(screen.getByRole("button", {name: "Recorded output"}));
    expect(screen.getByText(/"timer_id"/)).toBeTruthy();
    expect(read).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", {name: "Show all"}));
    fireEvent.click(await screen.findByRole("button", {name: "Details"}));
    expect(screen.getByText(/Then notify release owners/).textContent).toContain(prompt);
    expect(read).toHaveBeenCalledOnce();
    expect(read).toHaveBeenCalledWith("/live/v1/workspaces/ws_1/fleets/flt_1/turns/evt_1/items/f1%3A3", expect.anything());
    expect(screen.getByText(/^Next run/).querySelector("time")?.dateTime).toBe(new Date(TIMER_CREATED.fire_at).toISOString());
    expect(screen.getByText(/"timer_id"/)).toBeTruthy();
    expect(screen.queryByRole("button", {name: "Recorded output"})).toBeNull();
    fireEvent.click(screen.getByRole("button", {name: "Show less"}));
    expect(screen.queryByText(/Then notify release owners/)).toBeNull();
    expect(screen.getByRole("button", {name: "Recorded output"})).toBeTruthy();
  });

  it.each([
    {reason: "outside a thread", scoped: false, prompt: "Check deployment…"},
    {reason: "for a complete prompt", scoped: true, prompt: "Check deployment"},
  ])("hides Show all on a schedule $reason", ({scoped, prompt}) => {
    const outcome = {status: TOOL_CALL_STATUS.SUCCEEDED, callId: CALL_ID, outputHead: JSON.stringify(TIMER_CREATED)};
    const args = {duration_seconds: 120, prompt};
    const receipt = <ToolCallContent kind="schedule" name={TOOL_NAME.SCHEDULE}
      args={args} argsText={JSON.stringify(args)} outcome={outcome} state={outcome.status} settled turnId={TURN_ID} />;
    render(scoped ? <FleetScopeProvider {...SCOPE}>{receipt}</FleetScopeProvider> : receipt);
    expect(screen.getByText(/^Next run/)).toBeTruthy();
    expect(screen.queryByRole("button", {name: "Show all"})).toBeNull();
  });

  it("expands a settled plan with the complete recorded explanation and step", async () => {
    const explanation = "Why this matters. ".repeat(24) + "End of explanation.";
    const step = "Check each recorded file. ".repeat(18) + "Confirm the final path.";
    const preview = step.slice(0, 200) + "…";
    const fetchMock = stubRead(200, {
      arguments: {explanation, plan: [{step, status: "completed"}]},
      output: "Plan updated",
    });
    render(<FleetScopeProvider {...SCOPE}>
      <ToolCallContent kind="task" name={TOOL_NAME.UPDATE_PLAN} args={{plan: [{step: preview, status: "completed"}]}}
        argsText="" outcome={SAVED} state={TOOL_CALL_STATUS.SUCCEEDED} settled turnId={TURN_ID} />
    </FleetScopeProvider>);
    expect(screen.getByText(preview)).toBeTruthy();
    expect(fetchMock).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", {name: "Show all"}));
    expect(await screen.findByText(step)).toBeTruthy();
    expect(screen.getByText(explanation)).toBeTruthy();
    expect(screen.queryByText(preview)).toBeNull();
    fireEvent.click(screen.getByRole("button", {name: "Show less"}));
    expect(screen.getByText(preview)).toBeTruthy();
  });

  it("keeps recorded output when full plan arguments are missing steps or truncated", async () => {
    for (const [plan, truncated] of [[[], false], [[{step: "Incomplete", status: "pending"}], true]] as const) {
      stubRead(200, {arguments: {plan}, output: "Plan result retained", truncated_arguments: truncated});
      const view = renderOutput({name: TOOL_NAME.UPDATE_PLAN});
      expect(await screen.findByText("Plan result retained")).toBeTruthy();
      view.unmount();
    }
  });

  it.each([
    {explanation: "A complete rationale.", lineCount: 2, expands: false},
    {explanation: "Cut short…", lineCount: 2, expands: true},
    {explanation: "x".repeat(4_000), lineCount: 2, expands: false},
    {explanation: undefined, lineCount: 2, expands: true},
  ])("only offers a full read when the recorded plan may contain more text", ({explanation, lineCount, expands}) => {
    const step = "Check recorded paths";
    render(<FleetScopeProvider {...SCOPE}>
      <ToolCallContent kind="task" name={TOOL_NAME.UPDATE_PLAN} args={{explanation: explanation ?? null, plan: [{step, status: "completed"}]}}
        argsText="" outcome={{...SAVED, outputLineCount: lineCount}} state={TOOL_CALL_STATUS.SUCCEEDED} settled turnId={TURN_ID} />
    </FleetScopeProvider>);
    expect(screen.getByText(step)).toBeTruthy();
    expect(Boolean(screen.queryByRole("button", {name: "Show all"}))).toBe(expands);
  });

  it("renders a complete subagent hand-back as multiline text and discloses its JSON on request", async () => {
    const answer = `First line\n${"Evidence ".repeat(150)}`;
    stubRead(200, {call_id: CALL_ID, arguments: {target: 1}, output: JSON.stringify({status: "done", answer}), truncated: false});
    renderOutput({name: TOOL_NAME.WAIT_AGENT});
    expect(await screen.findByText("Subagent 1 · Done")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", {name: "Show more"}));
    expect(screen.getByText(/First line/).textContent?.trimEnd()).toBe(answer.trimEnd());
    expect(screen.queryByText(/"answer"/)).toBeNull();
    fireEvent.click(screen.getByRole("button", {name: "Recorded output"}));
    expect(screen.getByText(/"answer"/)).toBeTruthy();
  });

  it("test_inline_output_shows_full_output", async () => {
    const output = Array.from({ length: 224 }, (_, index) => `line ${index + 1}`).join("\n");
    const fetchMock = stubRead(200, { call_id: CALL_ID, arguments: { url: "https://api.example/run" }, truncated_arguments: false, output, output_line_count: 224, truncated: false });
    renderOutput();
    expect(screen.getByRole("region", { name: "Full tool output" })).toBeTruthy();
    expect(screen.queryByRole("dialog")).toBeNull();
    const status = screen.getByRole("status");
    expect(status.textContent).toBe(LOADING_LABEL);
    expect(status.getAttribute("aria-busy")).toBe("false");
    await screen.findByText("224 lines");
    expect(numbers().length).toBeLessThan(100);
    fireEvent.change(screen.getByRole("searchbox", {name: "Find in output"}), {target: {value: "line 224"}});
    await waitFor(() => expect(numbers()).toEqual(["224"]));
    expect(numbers().at(-1)).toBe("224");
    expect(screen.getByText("line 224")).toBeTruthy();
    // The id is encoded once, through the same-origin proxy.
    expect(fetchMock).toHaveBeenCalledWith(
      "/live/v1/workspaces/ws_1/fleets/flt_1/turns/evt_1/items/f1%3A3",
      expect.objectContaining({ redirect: "manual" }),
    );
    expect(screen.getByRole("button", { name: "Copy output" })).toBeTruthy();
    expect(screen.getByText("Details")).toBeTruthy();
    expect(screen.queryByText(OUTPUT_CUT_NOTE)).toBeNull();
  });

  it("should draw a whole edit's lines with its recorded counts and say when the output was cut", async () => {
    const before = `${"x".repeat(300)}\nkeep`;
    stubRead(200, { call_id: CALL_ID, arguments: { path: "big.md", edits: [{ old_text: before, new_text: "keep\nnew" }] }, output: "ok", truncated: true,
      changes: [{ path: "big.md", added: 24, removed: 8 }] });
    renderOutput({ name: TOOL_NAME.FILE_EDIT });
    await waitFor(() => expect(screen.getByText(OUTPUT_CUT_NOTE)).toBeTruthy());
    const rows = [...document.querySelectorAll("[data-diff]")].map((row) => row.getAttribute("data-diff"));
    expect(rows).toEqual(["removed", "context", "added"]);
    // The header counts are the runner's, not the drawn rows' one each way.
    expect(document.querySelector("[data-slot='code-diff']")?.textContent).toContain("+24 −8");
  });

  it("should count nothing from a whole edit's lines when the runner recorded no change", async () => {
    stubRead(200, { call_id: CALL_ID, arguments: { path: "a.md", edits: [{ old_text: "old", new_text: "new" }] }, output: "ok" });
    renderOutput({ name: TOOL_NAME.FILE_EDIT });
    await waitFor(() => expect(document.querySelectorAll("[data-diff]")).toHaveLength(2));
    expect(document.querySelector("[data-slot='code-diff']")?.textContent).not.toContain("+1");
  });

  it("should list a write's recorded files, which have no lines to draw", async () => {
    stubRead(200, { call_id: CALL_ID, arguments: { path: "src/a.rs", content: "fn main() {}" }, output: "ok",
      changes: [{ path: "src/a.rs", added: 1, removed: 0 }] });
    renderOutput({ name: TOOL_NAME.FILE_WRITE });
    await waitFor(() => expect(document.querySelector("[data-changed-file]")?.textContent).toBe("src/a.rs"));
    expect(document.querySelectorAll("[data-diff]")).toHaveLength(0);
  });

  it("should show no arguments when the full read carries none", async () => {
    stubRead(200, { arguments: [1], output: "done" });
    renderOutput();
    await waitFor(() => expect(screen.getByText("done")).toBeTruthy());
    expect(screen.queryByText("Details")).toBeNull();
  });

  it("test_inline_output_falls_back_when_not_kept", async () => {
    stubRead(HTTP_NOT_FOUND);
    renderOutput();
    await waitFor(() => expect(screen.getByText(NOT_KEPT_NOTE)).toBeTruthy());
    // Head from line 1, the gap marked, the tail where it falls.
    expect(numbers()).toEqual(["1", "2", "223", "224"]);
    expect(screen.getByText("⋯")).toBeTruthy();
    expect(screen.getByText("line 223")).toBeTruthy();
    // What the thread kept is not the whole output, so nothing offers to copy it.
    expect(screen.queryByRole("button", { name: "Copy output" })).toBeNull();
  });

  it("should fall back the same way when the read fails, and say it failed", async () => {
    stubRead(HTTP_ERROR);
    renderOutput();
    await waitFor(() => expect(screen.getByText(READ_FAILED_NOTE)).toBeTruthy());
    expect(numbers()).toEqual(["1", "2", "223", "224"]);
  });

  it("test_inline_output_aborts_its_read_on_close", () => {
    let sent: AbortSignal | undefined;
    vi.stubGlobal("fetch", vi.fn((_url: string, init: RequestInit) => {
      sent = init.signal ?? undefined;
      return new Promise<Response>(() => {});
    }));
    const view = renderOutput();
    expect(sent?.aborted).toBe(false);
    view.unmount();
    // Collapsing the output cancels its outstanding read.
    expect(sent?.aborted).toBe(true);
  });

  it("keeps the new scope visible when an aborted read answers late", async () => {
    const old = Promise.withResolvers<Response>();
    let signal: AbortSignal | null | undefined;
    vi.stubGlobal("fetch", vi.fn()
      .mockImplementationOnce((_url: string, init: RequestInit) => { signal = init.signal; return old.promise; })
      .mockResolvedValueOnce(Response.json({output: "current call"})));
    const view = renderOutput({embedded: true});
    view.rerender(<FleetToolOutput scope={{workspaceId: "ws_next", fleetId: "flt_next"}} turnId={TURN_ID}
      callId={CALL_ID} name={TOOL_NAME.HTTP_REQUEST} outcome={undefined} embedded />);
    expect(signal?.aborted).toBe(true);
    expect(await screen.findByText("current call")).toBeTruthy();
    await act(async () => old.resolve(Response.json({output: "late"})));
    expect(screen.getByText("current call")).toBeTruthy();
    expect(screen.queryByText("late")).toBeNull();
  });

  it("clears the previous output as soon as the call's scope changes", async () => {
    stubRead(200, {output: "previous call"});
    const view = renderOutput({embedded: true});
    expect(await screen.findByText("previous call")).toBeTruthy();
    vi.stubGlobal("fetch", vi.fn(() => new Promise<Response>(() => {})));
    view.rerender(<FleetToolOutput scope={{workspaceId: "ws_next", fleetId: "flt_next"}} turnId={TURN_ID}
      callId={CALL_ID} name={TOOL_NAME.HTTP_REQUEST} outcome={undefined} embedded />);
    expect(screen.queryByText("previous call")).toBeNull();
    expect(screen.getByRole("status").textContent).toBe(LOADING_LABEL);
  });

  it("test_inline_output_notes_dropped_arguments", async () => {
    stubRead(200, { call_id: CALL_ID, arguments: {}, truncated_arguments: true, output: "ok\n", output_line_count: 1, truncated: false });
    renderOutput({ name: TOOL_NAME.FILE_EDIT });
    await waitFor(() => expect(screen.getByText(ARGS_NOT_KEPT_NOTE)).toBeTruthy());
    expect(document.querySelectorAll("[data-diff]")).toHaveLength(0);
    expect(screen.queryByText("Details")).toBeNull();
  });

  it("keeps distant lines searchable without mounting the entire output", async () => {
    const output = Array.from({ length: 2_005 }, (_, index) => `l${index}`).join("\n");
    stubRead(200, { arguments: {}, output });
    renderOutput();
    await screen.findByText("2005 lines");
    expect(numbers().length).toBeLessThan(100);
    fireEvent.change(screen.getByRole("searchbox", {name: "Find in output"}), {target: {value: "L2004"}});
    await screen.findByText("1 of 2005 lines");
    expect(screen.getByText("l2004")).toBeTruthy();
    expect(numbers()).toEqual(["2005"]);
    expect(screen.getByRole("button", { name: "Copy output" })).toBeTruthy();
  });

  it("explains an empty search and restores the output when the query is cleared", async () => {
    stubRead(200, { arguments: {}, output: Array.from({ length: 201 }, (_, index) => `l${index}`).join("\n") });
    renderOutput();
    await screen.findByText("201 lines");
    const search = screen.getByRole("searchbox", {name: "Find in output"});
    fireEvent.change(search, {target: {value: "absent"}});
    expect(screen.getByText("No lines match your search.")).toBeTruthy();
    expect(numbers()).toEqual([]);
    fireEvent.change(search, {target: {value: ""}});
    await screen.findByText("201 lines");
    expect(numbers()[0]).toBe("1");
  });

  it("should draw the full output as literal text, never markup", async () => {
    const hostile = "**bold** <img src=x onerror=alert(1)>";
    stubRead(200, { arguments: {}, output: hostile });
    renderOutput();
    await waitFor(() => expect(screen.getByText(hostile)).toBeTruthy());
    expect(screen.getByRole("region", {name: "Full tool output"}).querySelector("img, strong")).toBeNull();
  });
});

describe("an outcome with nothing saved", () => {
  it("should draw the not-kept note and no rows for an outcome with nothing saved", async () => {
    stubRead(HTTP_NOT_FOUND);
    renderOutput({ outcome: {} });
    await waitFor(() => expect(screen.getByText(NOT_KEPT_NOTE)).toBeTruthy());
    expect(numbers()).toEqual([]);
  });
});

it("shows the hidden line count without offering an unavailable command history", () => {
  render(<ToolCallContent kind="command" name={TOOL_NAME.SHELL} args={{command: "git status"}}
    argsText="" outcome={SAVED} state={TOOL_CALL_STATUS.SUCCEEDED} settled turnId={TURN_ID} />);
  expect(screen.getByText("+222 lines")).toBeTruthy();
  expect(screen.queryByRole("button", {name: "Show all"})).toBeNull();
});
