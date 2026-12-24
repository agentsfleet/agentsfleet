import { expect, it, vi } from "vitest";
import { screen } from "@testing-library/react";
import * as activity from "@/components/domain/activity/tools/presentation/tool-call-activity";
import type { FleetToolCall, FleetTurnStatus } from "@/lib/streaming/fleet-stream-row";
import { TOOL_CALL_STATUS } from "@/lib/streaming/fleet-stream-tool-trace";
import { ev, mockStream, renderThread, threadElement } from "./fleet-thread/harness";

it("keeps unchanged tool activity out of streamed text updates and refreshes changed outcomes", () => {
  const tool: FleetToolCall = {startedAtMs: Date.now(), name: "file_read", callId: "read-source", args: {path: "src/parse.ts"}, done: true,
    status: TOOL_CALL_STATUS.SUCCEEDED, ms: 10, outputHead: "source"};
  const summary = vi.spyOn(activity, "toolGroupActivity");
  const update = (reply: string, tools = [tool], status: FleetTurnStatus = "received") => mockStream([
    ev({id: "render-owner", role: "user", actor: "operator", text: "Investigate", status, reply, tools}),
  ]);
  try {
    update("Starting");
    const view = renderThread();
    summary.mockClear();
    for (let index = 1; index <= 10; index++) {
      update(`Answer chunk ${index}`);
      view.rerender(threadElement());
    }
    console.info(`TOOL_GROUP_RECOMPUTATIONS text_updates=10 calls=${summary.mock.calls.length}`);
    expect(screen.getByText((_, element) => element?.tagName === "P" && element.textContent === "Answer chunk 10")).toBeTruthy();
    expect(summary).toHaveBeenCalledTimes(0);
    const failed = {...tool, status: TOOL_CALL_STATUS.FAILED, outputHead: "read refused"};
    update("Trying another way", [failed]);
    view.rerender(threadElement());
    expect(summary.mock.calls.length).toBeGreaterThan(0);
    expect(screen.getByRole("button", {name: "Tool activity: Tool results"})).toBeTruthy();

    update("Found the source", [failed, {...tool, callId: "retry-read"}], "processed");
    view.rerender(threadElement());
    expect(screen.getByRole("button", {name: /^Tool activity: Worked.* · 2 steps$/})).toBeTruthy();
  } finally {
    summary.mockRestore();
  }
});
