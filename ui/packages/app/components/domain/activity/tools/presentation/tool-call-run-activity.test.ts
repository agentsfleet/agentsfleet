import type { MessageState } from "@assistant-ui/react";
import { expect, it } from "vitest";
import { CELL_STATE } from "../copy/tool-call-copy";
import { toolGroupActivity, turnToolStates } from "./tool-call-activity";

const SUCCESS = CELL_STATE.SUCCEEDED;

function call(toolName: string, status: typeof CELL_STATE.SUCCEEDED | typeof CELL_STATE.FAILED) {
  return {type: "tool-call" as const, toolCallId: toolName, toolName, args: {}, argsText: "{}",
    result: {status, exitCode: toolName === "run_command" && status === SUCCESS ? 0 : undefined}};
}

it.each(["file_read", "git", "run_command", "web_fetch", "http_request", "mcp__docs__lookup", "memory_recall"])(
  "recognizes a later %s success outside the original group without hiding the final blocker", name => {
    const failed = {...call(name, CELL_STATE.FAILED), toolCallId: "earlier"};
    const success = {...call(name, SUCCESS), toolCallId: "later"};
    const blocked = {...call("propose_change", CELL_STATE.FAILED), toolCallId: "blocked"};
    const content = [failed, {type: "text", text: "Checking again."}, success, blocked] satisfies MessageState["content"];
    const overrides = turnToolStates(content, "fleet_error", false);
    expect(toolGroupActivity(content, [0], false, null, undefined, overrides)).toMatchObject({
      label: "Worked · 1 step", recoveredCalls: new Set(["earlier"]),
    });
    expect(overrides.has("blocked")).toBe(false);
    expect(toolGroupActivity(content, [2, 3], false, null, undefined, overrides).state).toBe(CELL_STATE.SETTLED);
    expect(turnToolStates([success, failed], "fleet_error", false).has("earlier")).toBe(false);
    expect(turnToolStates([failed], "cancelled", false).get("earlier")).toBe(CELL_STATE.ATTENTION);
  },
);

it("uses counts when the run did not end on a failed call", () => {
  const failed = {...call("unknown", CELL_STATE.FAILED), toolCallId: "failed"};
  const successful = {...call("run_command", SUCCESS), toolCallId: "next"};
  expect(toolGroupActivity([failed, successful], [0, 1], false, null, null).label)
    .toBe("1 tool, 1 command · 1 didn’t work");
  expect(toolGroupActivity([successful, failed], [0, 1], false, null, failed.toolCallId).label)
    .toBe("Failed: using tool · 1 tool, 1 command");
});
