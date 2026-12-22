import { describe, expect, it } from "vitest";
import type { ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import { TOOL_NAME } from "./tool-call-shape";
import { makesGood } from "./tool-recovery";

const call = (toolName: string, args: ToolArgs = {}) => ({toolName, args});

describe("a later step that makes a failed one good", () => {
  it("matches a write without a URL only to another write without one", () => {
    const failed = call(TOOL_NAME.HTTP_REQUEST, {method: "POST"});
    expect(makesGood(failed, call(TOOL_NAME.HTTP_REQUEST, {method: "POST"}))).toBe(true);
    expect(makesGood(failed, call(TOOL_NAME.HTTP_REQUEST, {method: "POST", url: "https://example.com"}))).toBe(false);
  });

  it("names a process by its session when it has no process ID, and by nothing when it has neither", () => {
    const bySession = call(TOOL_NAME.MANAGE_PROCESS, {session_id: "s1"});
    expect(makesGood(bySession, call(TOOL_NAME.MANAGE_PROCESS, {session_id: "s1"}))).toBe(true);
    expect(makesGood(bySession, call(TOOL_NAME.MANAGE_PROCESS, {session_id: "s2"}))).toBe(false);
    expect(makesGood(call(TOOL_NAME.MANAGE_PROCESS), call(TOOL_NAME.MANAGE_PROCESS))).toBe(true);
    expect(makesGood(call(TOOL_NAME.MANAGE_PROCESS), bySession)).toBe(false);
  });

  it("keeps a git call without a subcommand apart from one with a subcommand", () => {
    expect(makesGood(call(TOOL_NAME.GIT), call(TOOL_NAME.GIT))).toBe(true);
    expect(makesGood(call(TOOL_NAME.GIT), call(TOOL_NAME.GIT, {args: ["status"]}))).toBe(false);
  });

  it("keeps a trigger, an access request, a schedule or a browser call without its name apart from a named one", () => {
    expect(makesGood(call(TOOL_NAME.TRIGGER_ADD), call(TOOL_NAME.TRIGGER_ADD, {kind: "mention"}))).toBe(false);
    expect(makesGood(call(TOOL_NAME.REQUEST_ACCESS), call(TOOL_NAME.REQUEST_ACCESS, {name: "slack"}))).toBe(false);
    expect(makesGood(call(TOOL_NAME.SCHEDULE), call(TOOL_NAME.SCHEDULE, {action: "list"}))).toBe(false);
    expect(makesGood(call(TOOL_NAME.BROWSER), call(TOOL_NAME.BROWSER))).toBe(true);
  });
});
