import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { FleetTurn } from "@/lib/streaming/fleet-stream-row";
import { launchReviewTurn } from "@/tests/e2e/fixtures/launch-review-activity";
import { readActivityTrace } from "./fleet-activity-trace";
import { FleetActivityTrace } from "./FleetActivityTrace";
import { readToolResult, replyParts } from "./fleetReplyMessage";

vi.mock("./fleet-activity-trace", {spy: true});
afterEach(() => {cleanup(); vi.clearAllMocks();});

it("keeps completed tool results and renders the work trace once as an answer grows", () => {
  const turn = launchReviewTurn(200_000);
  const results = new Set<ReturnType<typeof readToolResult>>();
  function activity(reply: string, tools: FleetTurn["tools"] = turn.tools) {
    const parts = replyParts({...turn, status: "received", reply, tools});
    for (const part of parts) {
      if (part.type === "tool-call") results.add(readToolResult(part.result));
    }
    return <FleetActivityTrace data={parts.find(part => part.type === "data")?.data} />;
  }

  const view = render(activity(""));
  expect(screen.getByText("Read 3 files")).toBeTruthy();
  for (let count = 1; count <= 25; count++) view.rerender(activity("Passed. ".repeat(count)));
  expect(results.has(undefined)).toBe(false);
  expect({resultObjects: results.size, traceReads: vi.mocked(readActivityTrace).mock.calls.length})
    .toEqual({resultObjects: 19, traceReads: 1});

  view.rerender(activity("A correction.", turn.tools?.slice(1)));
  expect(screen.getByText("Read 2 files")).toBeTruthy();
  expect(readActivityTrace).toHaveBeenCalledTimes(2);
});
