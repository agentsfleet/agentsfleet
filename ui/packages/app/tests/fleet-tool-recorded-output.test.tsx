import { ev, mockStream, threadElement } from "./fleet-thread/harness";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { SHOW_ALL_LABEL, SHOW_LESS_LABEL } from "@/components/domain/shared/chat/InlineOutputToggle";
import { TOOL_NAME } from "@/components/domain/activity/tools/presentation/tool-call-shape";
import type { FleetTurnStatus } from "@/lib/streaming/fleet-stream-row";
import { NOW, PROCESSED, RECEIVED, call, renderThread, renderCalls, savedAndLiveTurns } from "./fleet-tool-calls.fixtures";

const CALL_ID = "f1:0";
const cells = () => [...document.querySelectorAll<HTMLElement>("li[data-tool]")];

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
});

afterEach(() => {
  vi.useRealTimers();
});

describe("FleetThread — stored tool output", () => {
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
    const {live, reloaded} = savedAndLiveTurns();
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
    expect(liveCells[1]).toContain("Tried making request POST https://x/ Recovered");
    expect(liveCells[1]).toContain("Recorded input");
    expect(liveCells[1]).not.toContain('"method"');
    fireEvent.click(within(cells()[1]!).getByRole("button", {name: "Recorded input"}));
    expect(cells()[1]!.textContent).toContain('"method": "POST"');
  });
});
