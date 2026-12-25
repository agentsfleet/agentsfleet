import { expect, it, vi } from "vitest";
import { screen } from "@testing-library/react";
import * as activity from "@/components/domain/activity/tools/presentation/tool-call-activity";
import * as adapters from "@/components/domain/conversation/thread/fleet-chat-adapters";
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

it("does not rebuild settled message elements when a different reply streams", () => {
  const history = Array.from({length: 30}, (_, index) => ev({
    id: `saved-${index}`, role: "user", actor: "operator", text: `Confirm issue ${index}`,
    reply: `## Result ${index}\n\n${"**Recorded** evidence for the checked release.\n\n".repeat(20)}`,
  }));
  const element = vi.spyOn(adapters, "fleetChatElements");
  const active = ev({id: "active", role: "user", actor: "operator", text: "Check the next release", status: "received"});
  try {
    mockStream([...history, active]);
    const view = renderThread();
    expect(element.mock.calls.filter(([message]) => message.id.startsWith("saved-"))).toHaveLength(60);
    element.mockClear();
    for (let chunk = 1; chunk <= 8; chunk++) {
      mockStream([...history, {...active, reply: "New evidence. ".repeat(chunk)}]);
      view.rerender(threadElement());
    }
    expect(element.mock.calls.filter(([message]) => message.id.startsWith("saved-"))).toHaveLength(0);
    expect(element.mock.calls.filter(([message]) => message.id === "active:reply")).toHaveLength(8);
  } finally {
    element.mockRestore();
  }
});
