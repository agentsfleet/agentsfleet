import type { MessageState } from "@assistant-ui/react";
import type { ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import { describe, expect, it } from "vitest";
import { CELL_STATE } from "../copy/tool-call-copy";
import { receiptActivity, recordedToolState, toolActivity, toolGroupActivity, turnToolStates } from "./tool-call-activity";
import { ARGS_NOT_RECORDED, TOOL_NAME } from "./tool-call-shape";
import { leftRunning } from "@/tests/helpers/background-process";

const GITHUB = "https://api.github.com/repos/agentsfleet/linkwarden";
const SUCCESS = CELL_STATE.SUCCEEDED;
const RUNNING = CELL_STATE.RUNNING;

describe("recorded tool activity", () => {
  it("shows the approved-access glyph only for a successful receipt naming available workspace access", () => {
    const held = {status: SUCCESS, outputHead: "github is already available to this fleet, and this run holds it."};
    const args = {name: "github"};
    expect(receiptActivity(TOOL_NAME.REQUEST_ACCESS, args, SUCCESS, held)).toMatchObject({kind: "approved-access", label: "Access already available", target: args.name});
    expect(receiptActivity(TOOL_NAME.REQUEST_ACCESS, {name: "other"}, SUCCESS, held).kind).toBe("access");
    expect(receiptActivity(TOOL_NAME.REQUEST_ACCESS, undefined, SUCCESS, held).kind).toBe("access");
    expect(receiptActivity(TOOL_NAME.REQUEST_ACCESS, args, RUNNING, undefined).kind).toBe("access");
    expect(receiptActivity(TOOL_NAME.REQUEST_ACCESS, args, CELL_STATE.FAILED, {...held, status: CELL_STATE.FAILED}).kind).toBe("access");
  });
  it.each([
    [TOOL_NAME.FLEET_ACTIVITY, {}, "Reading fleet activity", "Read fleet activity", ""],
    [TOOL_NAME.FLEET_STEER, {fleet_id: "bob-id"}, "Sending fleet message", "Sent fleet message", ""],
    [TOOL_NAME.WEB_SEARCH, {query: "IANA example domains"}, "Searching the web", "Searched the web", "IANA example domains"],
    [TOOL_NAME.WEB_SEARCH, {}, "Searching the web", "Searched the web", ""],
    [TOOL_NAME.WEB_FETCH, {}, "Reading page", "Read page", ""],
    [TOOL_NAME.WEB_FETCH, {url: "http://iana.org/help"}, "Reading page", "Read page", "http://iana.org/help"],
    [TOOL_NAME.WEB_FETCH, {url: "file:///tmp/report"}, "Reading page", "Read page", ""],
    [TOOL_NAME.WEB_FETCH, {url: "https://:secret@iana.org/help"}, "Reading page", "Read page", ""],
    [TOOL_NAME.WEB_FETCH, {url: "https://iana.org/help?sig=private#fragment"}, "Reading page", "Read page", "https://iana.org/help"],
    [TOOL_NAME.WEB_FETCH, {url: "https://author:pass@iana.org/help"}, "Reading page", "Read page", ""],
    [TOOL_NAME.FILE_READ, {path: "/workspace/a.ts"}, "Reading file", "Read file", "a.ts"],
    [TOOL_NAME.FILE_WRITE, {path: "a.ts"}, "Writing", "Wrote", "a.ts"],
    [TOOL_NAME.FILE_EDIT, {path: "a.ts"}, "Editing", "Edited", "a.ts"],
    [TOOL_NAME.APPLY_PATCH, {}, "Editing files", "Edited files", ""],
    [TOOL_NAME.RUN_COMMAND, {command_line: "bun run test\necho later"}, "Running command", "Ran command", "bun run test"],
    [TOOL_NAME.SHELL, {command: "ls"}, "Running command", "Ran command", "ls"],
    [TOOL_NAME.MEMORY_STORE, {key: "finding"}, "Saving memory", "Saved memory", "finding"],
    [TOOL_NAME.MEMORY_FORGET, {key: "finding"}, "Forgetting memory", "Forgot memory", "finding"],
    [TOOL_NAME.MEMORY_RECALL, {query: "finding"}, "Recalling memory", "Recalled memory", "finding"],
    [TOOL_NAME.MEMORY_LIST, {}, "Listing memories", "Listed memories", ""],
    [TOOL_NAME.SCHEDULE, {duration_seconds: 120, prompt: "Check the deploy\nthen report"}, "Scheduling a follow-up", "Scheduled a follow-up", "Check the deploy…"],
    [TOOL_NAME.SCHEDULE, {action: "list"}, "Listing schedules", "Listed schedules", ""],
    [TOOL_NAME.SCHEDULE, {action: "cancel", timer_id: "timer-1"}, "Removing schedule", "Removed schedule", "timer-1"],
    [TOOL_NAME.MANAGE_PROCESS, {action: "send_input", process_id: 31, input: "y\n"}, "Sending session input", "Sent session input", "session 31"],
    [TOOL_NAME.MANAGE_PROCESS, {action: "status", process_id: 31}, "Reading session output", "Read session output", "session 31"],
    [TOOL_NAME.MANAGE_PROCESS, {action: "kill", process_id: 31}, "Stopping command", "Stopped command", "session 31"],
    [TOOL_NAME.MANAGE_PROCESS, {action: "list"}, "Reading session output", "Read session output", ""],
    [TOOL_NAME.RUN_COMMAND, {command_line: "cargo test"}, "Running command", "Ran command", "cargo test"],
    [TOOL_NAME.GIT, {args: ["rev-parse", "--show-toplevel"]}, "Scoping workspace", "Scoped workspace", ""],
    [TOOL_NAME.GIT, {args: ["status", "--short"]}, "Checking changes", "Checked changes", ""],
    [TOOL_NAME.GIT, {args: ["diff"]}, "Checking changes", "Checked changes", ""],
    [TOOL_NAME.PROPOSE_CHANGE, {}, "Validating and publishing changes", "Published tested changes", ""],
    [TOOL_NAME.GIT, {args: ["log"]}, "Running Git command", "Ran Git command", ""],
    [TOOL_NAME.DELEGATE, {}, "Delegating", "Delegated", TOOL_NAME.DELEGATE],
    ["unknown_tool", {credential: "hidden-input"}, "Using", "Used", "unknown_tool"],
    [TOOL_NAME.UPDATE_PLAN, {plan: []}, "Updating plan", "Updated plan", "0 steps"],
    [TOOL_NAME.HTTP_REQUEST, {url: `${GITHUB}/pulls`, method: "POST"}, "Opening pull request", "Opened pull request", "agentsfleet/linkwarden"],
    [TOOL_NAME.HTTP_REQUEST, {url: `${GITHUB}/git/trees/sha?recursive=1`}, "Listing files", "Listed files", "agentsfleet/linkwarden"],
    [TOOL_NAME.HTTP_REQUEST, {url: `${GITHUB}/contents`}, "Listing files", "Listed files", "agentsfleet/linkwarden"],
    [TOOL_NAME.HTTP_REQUEST, {url: `${GITHUB}/contents/apps/web/a.ts`}, "Reading file", "Read file", "apps/web/a.ts"],
    [TOOL_NAME.HTTP_REQUEST, {url: `${GITHUB}/actions/jobs/77/logs`}, "Reading job log", "Read job log", "agentsfleet/linkwarden"],
    [TOOL_NAME.HTTP_REQUEST, {url: `${GITHUB}/actions/runs/77/attempts/1`}, "Reading CI status", "Read CI status", "agentsfleet/linkwarden"],
    [TOOL_NAME.HTTP_REQUEST, {url: `${GITHUB}/git/ref/heads/dev`}, "Checking branch head", "Checked branch head", "agentsfleet/linkwarden"],
    [TOOL_NAME.HTTP_REQUEST, {url: GITHUB}, "Checking repository access", "Checked repository access", "agentsfleet/linkwarden"],
    [TOOL_NAME.HTTP_REQUEST, {url: "https://api.github.com/user"}, "Making request", "Made request", "GET https://api.github.com/user"],
    [TOOL_NAME.HTTP_REQUEST, {url: `${GITHUB}/issues`}, "Making request", "Made request", `GET ${GITHUB}/issues`],
    [TOOL_NAME.HTTP_REQUEST, {url: "https://api.example.test/readyz"}, "Checking environment", "Checked environment", "https://api.example.test"],
    [TOOL_NAME.HTTP_REQUEST, {url: "https://api.example.test/healthz"}, "Checking environment", "Checked environment", "https://api.example.test"],
    [TOOL_NAME.HTTP_REQUEST, {url: "https://api.example.test/v1/workspaces/owner"}, "Checking workspace access", "Checked workspace access", "owner"],
    [TOOL_NAME.HTTP_REQUEST, {url: "https://api.example.test/readyz", method: "POST"}, "Making request", "Made request", "POST https://api.example.test/readyz"],
    [TOOL_NAME.HTTP_REQUEST, {url: "https://user:password@example.test/path?token=hidden#fragment"}, "Making request", "Made request", "GET https://example.test/path"],
    [TOOL_NAME.HTTP_REQUEST, {url: "data:text/plain,private"}, "Making request", "Made request", ""],
    [TOOL_NAME.MANAGE_PROCESS, {}, "Reading session output", "Read session output", ""],
    [TOOL_NAME.UPDATE_PLAN, {}, "Updating plan", "Updated plan", ""],
    [TOOL_NAME.UPDATE_PLAN, {plan: [{}]}, "Updating plan", "Updated plan", "1 step"],
    [TOOL_NAME.HTTP_REQUEST, {url: "not a URL"}, "Making request", "Made request", ""],
  ] satisfies [string, ToolArgs, string, string, string][])("names the actual action %#", (name, args, running, done, target) => {
    expect(toolActivity(name, args, RUNNING)).toMatchObject({label: running, target, state: RUNNING});
    expect(toolActivity(name, args, SUCCESS)).toMatchObject({label: done, target, state: SUCCESS});
  });

  it("says when a schedule call kept no arguments instead of guessing which action it took", () => {
    expect(toolActivity(TOOL_NAME.SCHEDULE, undefined, SUCCESS)).toMatchObject({kind: "schedule", label: "Used schedule", target: ARGS_NOT_RECORDED});
  });

  it("distinguishes failed, interrupted and unconfirmed requests from completed effects", () => {
    for (const state of [CELL_STATE.FAILED, CELL_STATE.INTERRUPTED, CELL_STATE.SETTLED]) {
      const activity = toolActivity(TOOL_NAME.HTTP_REQUEST, {url: `${GITHUB}/pulls`, method: "POST"}, state);
      expect(activity.label).not.toContain("Opened"); expect(activity.state).toBe(state);
      expect(activity.label).toMatch(/^(Failed|Interrupted|Outcome unavailable): opening pull request$/);
    }
    expect(toolActivity(TOOL_NAME.FILE_READ, undefined, RUNNING).target).toBe(ARGS_NOT_RECORDED);
    expect(toolActivity(TOOL_NAME.HTTP_REQUEST, undefined, RUNNING).target).toBe(ARGS_NOT_RECORDED);
    expect(toolActivity(TOOL_NAME.RUN_COMMAND, undefined, RUNNING).target).toBe("");
    expect(toolActivity(TOOL_NAME.GIT, undefined, RUNNING).label).toBe("Running Git command");
  });

  it("does not inspect full file contents or diffs to label a collapsed action", () => {
    const args = Object.defineProperties({path: "large.ts"}, {
      content: {get() {throw new Error("large content was read");}}, edits: {get() {throw new Error("diff was parsed");}},
    });
    expect(toolActivity(TOOL_NAME.FILE_WRITE, args, RUNNING).target).toBe("large.ts");
    expect(toolActivity(TOOL_NAME.FILE_EDIT, args, SUCCESS).label).toBe("Edited");
  });

  it("summarizes only the group's own actions and preserves mixed outcomes", () => {
    const content = [part("file_read", SUCCESS), {type: "text", text: "reply"}, part("file_write", CELL_STATE.FAILED), part("unknown", SUCCESS)] satisfies MessageState["content"];
    expect(toolGroupActivity(content, [0], false).label).toBe("Read file");
    expect(toolGroupActivity(content, [0, 2, 3], false)).toMatchObject({state: CELL_STATE.SETTLED, label: "Tool results · 3 tools"});
    expect(toolGroupActivity([part("file_read", SUCCESS), part("file_read", SUCCESS)], [0, 1], false).label).toBe("Worked · 2 tools");
    expect(toolGroupActivity([part("file_read", CELL_STATE.INTERRUPTED), part("file_read", SUCCESS)], [0, 1], false).state).toBe(CELL_STATE.INTERRUPTED);
    expect(toolGroupActivity([part("unknown")], [0], false)).toMatchObject({label: "Interrupted: using", target: "unknown"});
    expect(toolGroupActivity([{...part("unknown"), result: {}}], [0], false)).toMatchObject({label: "Outcome unavailable: using", target: "unknown"});
    expect(toolGroupActivity([part("file_read", SUCCESS), part("run_command", SUCCESS)], [0, 1], false).label).toBe("Worked · 1 tool, 1 command");
    expect(toolGroupActivity([part("shell", SUCCESS), part("run_command", SUCCESS)], [0, 1], false).label).toBe("Worked · 2 commands");
    expect(toolGroupActivity([part("file_read", CELL_STATE.INTERRUPTED), part("unknown", SUCCESS)], [0, 1], false).label).toBe("Interrupted · 2 tools");
    expect(toolGroupActivity([{...part("unknown"), result: {}}, part("file_read", SUCCESS)], [0, 1], false).label).toBe("Outcome unavailable · 2 tools");
    expect(toolGroupActivity(content, [1, 99], false)).toMatchObject({label: "Tool activity", state: CELL_STATE.SETTLED});
  });

  it("summarizes a search followed by a successful page read and preserves other outcomes", () => {
    const search = part(TOOL_NAME.WEB_SEARCH, SUCCESS);
    const read = part(TOOL_NAME.WEB_FETCH, SUCCESS);
    expect(toolGroupActivity([search, read], [0, 1], false)).toMatchObject({label: "Searched the web and read a page", state: SUCCESS});
    expect(toolGroupActivity([read, search], [0, 1], false).label).toBe("Worked · 2 tools");
    expect(toolGroupActivity([search, part(TOOL_NAME.WEB_FETCH, CELL_STATE.FAILED)], [0, 1], false).label).toBe("Tool results · 2 tools");
    expect(toolGroupActivity([search, part(TOOL_NAME.WEB_FETCH)], [0, 1], true).label).toBe("Reading page");
  });

  it.each([TOOL_NAME.FLEET_ACTIVITY, TOOL_NAME.FLEET_STEER, "unregistered_action"])("summarizes the completed call %s with its recorded run duration", name => {
    expect(toolGroupActivity([part(name, SUCCESS)], [0], false, 2000).label).toBe("Worked for 2s · 1 tool");
    expect(toolGroupActivity([part(name, SUCCESS)], [0], false).label).toBe("Worked · 1 tool");
  });

  it("names a single remote operation and its server without reading arguments", () => {
    const call = Object.defineProperty(part("mcp__service-desk__list_issues", SUCCESS), "args", {
      get() {throw new Error("The summary read the payload");},
    });
    expect(toolGroupActivity([call], [0], false).label).toBe("List issues · Service desk");
    expect(toolGroupActivity([part("mcp__linear__get_issue", SUCCESS)], [0], false).label).toBe("Get issue · Linear");
    expect(toolGroupActivity([part("mcp__sentry__list_projects", SUCCESS)], [0], false).label).toBe("List projects · Sentry");
    expect(toolGroupActivity([part("mcp__docs__---", SUCCESS)], [0], false).label).toBe("Worked · 1 tool");
  });

  it("summarizes completed work without reading the tools' arguments", () => {
    const recorded = Object.defineProperty(part(TOOL_NAME.FLEET_STEER, SUCCESS), "args", {
      get() {throw new Error("A collapsed work summary read a tool payload");},
    });
    expect(toolGroupActivity([recorded], [0], false, 3030).label).toBe("Worked for 3s · 1 tool");
    expect(toolGroupActivity([recorded, recorded], [0, 1], false).label).toBe("Worked · 2 tools");
  });

  it.each([
    [TOOL_NAME.RUN_COMMAND, SUCCESS], [TOOL_NAME.SHELL, CELL_STATE.FAILED], [TOOL_NAME.SHELL, undefined],
  ] as const)("keeps the exit on a recovered %s receipt with status %s", (tool, status) => {
    const probe = {...part(tool), toolCallId: "probe", result: {status, exitCode: 2}};
    const retry = part(TOOL_NAME.RUN_COMMAND, SUCCESS);
    const content = [probe, retry];
    expect(toolGroupActivity(content, [0, 1], false, 2300)).toMatchObject({
      state: CELL_STATE.SUCCEEDED, label: "Worked for 2s · 2 steps", recoveredCalls: new Set(["probe"]),
    });
    expect(toolGroupActivity(content, [0], false).state).toBe(CELL_STATE.FAILED);
    expect(toolGroupActivity([retry, probe], [0, 1], false).label).toBe("Tool results · 2 commands");
    expect(toolGroupActivity([probe, {...probe, toolCallId: "retry"}], [0, 1], false).label).toBe("2 of 2 commands failed");
  });

  it("shows the current call while the group is live and reports an unresolved failure after it stops", () => {
    const probe = {...part(TOOL_NAME.SHELL), toolCallId: "probe", result: {status: CELL_STATE.FAILED, exitCode: 1}};
    const retry = {...part(TOOL_NAME.SHELL), toolCallId: "retry", args: {command: "pnpm test"}};
    expect(toolGroupActivity([probe, retry], [0, 1], true)).toMatchObject({state: RUNNING, label: "Running command", target: "pnpm test"});
    const access = {...part(TOOL_NAME.REQUEST_ACCESS, CELL_STATE.FAILED), toolCallId: "access"};
    expect(toolGroupActivity([access, retry], [0, 1], true)).toMatchObject({state: RUNNING, label: "Running command", target: "pnpm test"});
    expect(toolGroupActivity([access, retry], [0, 1], false).state).toBe(CELL_STATE.FAILED);
  });

  it("keeps a failed turn's final command out of recovery when only diagnostics succeeded afterward", () => {
    const probe = {...part(TOOL_NAME.SHELL), result: {status: SUCCESS, exitCode: 1}};
    const read = part(TOOL_NAME.FILE_READ, SUCCESS);
    const content = [part(TOOL_NAME.RUN_COMMAND, SUCCESS), probe, read];
    expect(toolGroupActivity(content, [0, 1, 2], false).label).toBe("Worked · 3 steps");
    const group = toolGroupActivity(content, [0, 1, 2], false, null, probe.toolCallId);
    expect(group).toMatchObject({label: "Tool results · 1 tool, 2 commands", state: CELL_STATE.SETTLED});
    expect(group.recoveredCalls).toBeUndefined();
    expect(toolGroupActivity([probe, read], [0, 1], false).recoveredCalls).toBeUndefined();
  });

  it.each([
    ["a lookup that found nothing, once any later step works", [TOOL_NAME.FILE_READ, {path: "watch-log.md"}], [TOOL_NAME.FILE_WRITE, {path: "watch-log.md"}]],
    ["a command refused for its arguments, once a command runs", [TOOL_NAME.RUN_COMMAND, {commandLine: "ls"}], [TOOL_NAME.RUN_COMMAND, {command_line: "ls"}]],
    ["a write, once the same file is written", [TOOL_NAME.FILE_EDIT, {path: "a.ts"}], [TOOL_NAME.FILE_WRITE, {path: "/workspace/a.ts"}]],
    ["a page read, once another page is read", [TOOL_NAME.WEB_FETCH, {url: "https://a.test"}], [TOOL_NAME.WEB_FETCH, {url: "https://b.test"}]],
    ["a GET, once another GET answers", [TOOL_NAME.HTTP_REQUEST, {url: "https://a.test"}], [TOOL_NAME.HTTP_REQUEST, {url: "https://b.test", method: "GET"}]],
    ["a POST, once the same request succeeds", [TOOL_NAME.HTTP_REQUEST, {url: `${GITHUB}/pulls`, method: "POST"}], [TOOL_NAME.HTTP_REQUEST, {url: `${GITHUB}/pulls`, method: "POST"}]],
    ["a trigger, once one of its kind is added", [TOOL_NAME.TRIGGER_ADD, {kind: "mention", channel: "#ops"}], [TOOL_NAME.TRIGGER_ADD, {kind: "mention", channel: "C042"}]],
    ["a connected tool, once it answers", ["mcp__posthog__exec", {}], ["mcp__posthog__exec", {}]],
  ] satisfies [string, [string, ToolArgs], [string, ToolArgs]][])("recovers %s", (_case, [failedName, failedArgs], [laterName, laterArgs]) => {
    const failed = {...part(failedName, CELL_STATE.FAILED), toolCallId: "failed", args: failedArgs};
    const later = {...part(laterName, SUCCESS), toolCallId: "later", args: laterArgs};
    const group = toolGroupActivity([failed, later], [0, 1], false);
    expect(group.label).toMatch(/^Worked · /);
    expect(group).toMatchObject({state: CELL_STATE.SUCCEEDED, recoveredCalls: new Set(["failed"])});
    expect(toolGroupActivity([later, failed], [0, 1], false).recoveredCalls).toBeUndefined();
    const retrying = toolGroupActivity([failed, {...later, result: undefined}], [0, 1], true);
    expect(retrying.state).toBe(RUNNING);
  });

  it.each([
    ["a write of another file", [TOOL_NAME.FILE_WRITE, {path: "a.ts"}], [TOOL_NAME.FILE_WRITE, {path: "b.ts"}]],
    ["a read of the file that was not written", [TOOL_NAME.FILE_WRITE, {path: "a.ts"}], [TOOL_NAME.FILE_READ, {path: "a.ts"}]],
    ["a GET after a refused POST", [TOOL_NAME.HTTP_REQUEST, {url: `${GITHUB}/pulls`, method: "POST"}], [TOOL_NAME.HTTP_REQUEST, {url: `${GITHUB}/pulls`}]],
    ["a trigger of another kind", [TOOL_NAME.TRIGGER_ADD, {kind: "mention"}], [TOOL_NAME.TRIGGER_ADD, {kind: "github"}]],
    ["access to another service", [TOOL_NAME.REQUEST_ACCESS, {name: "slack"}], [TOOL_NAME.REQUEST_ACCESS, {name: "github"}]],
    ["a list of the schedules after one was refused", [TOOL_NAME.SCHEDULE, {action: "create"}], [TOOL_NAME.SCHEDULE, {action: "list"}]],
    ["input to another process", [TOOL_NAME.MANAGE_PROCESS, {process_id: 7}], [TOOL_NAME.MANAGE_PROCESS, {process_id: 8}]],
    ["a status after a refused push", [TOOL_NAME.GIT, {args: ["push"]}], [TOOL_NAME.GIT, {args: ["status"]}]],
  ] satisfies [string, [string, ToolArgs], [string, ToolArgs]][])("does not infer recovery when the later success was %s", (_case, [failedName, failedArgs], [laterName, laterArgs]) => {
    const failed = {...part(failedName, CELL_STATE.FAILED), toolCallId: "failed", args: failedArgs};
    const later = {...part(laterName), toolCallId: "later", args: laterArgs, result: {status: SUCCESS, exitCode: 0}};
    const group = toolGroupActivity([failed, later], [0, 1], false);
    expect(group.state).toBe(CELL_STATE.SETTLED);
    expect(group.recoveredCalls).toBeUndefined();
  });

  it("names a recovered call as tried, never as done", () => {
    const failed = {status: CELL_STATE.FAILED};
    expect(receiptActivity(TOOL_NAME.FILE_READ, {path: "a.ts"}, CELL_STATE.RECOVERED, failed).label).toBe("Tried reading file");
    expect(receiptActivity(TOOL_NAME.SHELL, {command: "ls"}, CELL_STATE.RECOVERED, {...failed, exitCode: 2}).label).toBe("Ran command");
  });

  it.each([TOOL_NAME.REQUEST_ACCESS, TOOL_NAME.HTTP_REQUEST, "mcp__server__read", "notify", TOOL_NAME.FILE_WRITE])(
    "summarizes a %s tool error and a successful command as mixed results", name => {
      const failure = part(name, CELL_STATE.FAILED);
      const retry = part(TOOL_NAME.RUN_COMMAND, SUCCESS);
      const group = toolGroupActivity([failure, retry], [0, 1], false);
      expect(group).toMatchObject({state: CELL_STATE.SETTLED, label: "Tool results · 1 tool, 1 command"});
      expect(group.recoveredCalls).toBeUndefined();
    },
  );

  it("names a failed publication when no work in its group succeeded", () => {
    const test = {...part(TOOL_NAME.SHELL), result: {status: CELL_STATE.FAILED, exitCode: 1}};
    const publish = part(TOOL_NAME.PROPOSE_CHANGE, CELL_STATE.FAILED);
    const group = toolGroupActivity([test, publish], [0, 1], false);
    expect(group.state).toBe(CELL_STATE.FAILED);
    expect(group.label).toBe("Failed: validating and publishing changes · 1 more failure · 1 tool, 1 command");
    expect(group.recoveredCalls).toBeUndefined();
  });

  it("counts failed commands including nonzero exits without treating an interruption as a failure", () => {
    const passed = part(TOOL_NAME.SHELL, SUCCESS);
    const failed = {...part(TOOL_NAME.RUN_COMMAND), result: {status: SUCCESS, exitCode: 1}};
    const interrupted = part(TOOL_NAME.SHELL, CELL_STATE.INTERRUPTED);
    expect(toolGroupActivity([passed, failed, interrupted], [0, 1, 2], false)).toMatchObject({
      state: CELL_STATE.SETTLED, label: "Tool results · 3 commands",
    });
    expect(toolGroupActivity([failed, interrupted], [0, 1], false)).toMatchObject({
      state: CELL_STATE.FAILED, label: "1 of 2 commands failed",
    });
    expect(toolGroupActivity([failed, part(TOOL_NAME.SHELL, CELL_STATE.FAILED)], [0, 1], false).label).toBe("2 of 2 commands failed");
  });

  it("identifies the failing action without promoting arguments, output or private tool names into a heading", () => {
    const interrupted = part(TOOL_NAME.FILE_READ, CELL_STATE.INTERRUPTED);
    const failed = Object.defineProperty(part(TOOL_NAME.SHELL, CELL_STATE.FAILED), "args", {
      get() {throw new Error("A collapsed group read a command line");},
    });
    const task = part(TOOL_NAME.TASK_START, CELL_STATE.FAILED);
    const unknown = part("private_tool", CELL_STATE.FAILED);
    const pull = {...part(TOOL_NAME.HTTP_REQUEST, CELL_STATE.FAILED), args: {url: `${GITHUB}/pulls?token=private`, method: "POST"}};
    expect(toolGroupActivity([interrupted, pull], [0, 1], false)).toMatchObject({label: "Failed: opening pull request · 2 tools", target: ""});
    expect(toolGroupActivity([interrupted, failed], [0, 1], false).label).toBe("Command failed · 1 tool, 1 command");
    expect(toolGroupActivity([interrupted, task, interrupted], [0, 1, 2], false).label).toBe("Failed: starting background task · 3 tools");
    expect(toolGroupActivity([interrupted, unknown], [0, 1], false).label).toBe("Failed: using tool · 2 tools");
    expect(toolGroupActivity([failed, task], [0, 1], false).label).toBe("Command failed · 1 more failure · 1 tool, 1 command");
    expect(toolGroupActivity([task, failed, unknown], [0, 1, 2], false).label).toBe("Failed: starting background task · 2 more failures · 2 tools, 1 command");
  });

  it("shows current work and the number of concurrently active calls", () => {
    expect(toolGroupActivity([part("file_read")], [0], true)).toMatchObject({label: "Reading file", target: "a.ts", state: RUNNING});
    const group = toolGroupActivity([part("file_read"), part("file_write")], [0, 1], true);
    expect(group.state).toBe(RUNNING); expect(group.target).toBe("a.ts · 2 active");
  });

  it.each([
    [138000, "Worked for 2m 18s"], [0, "Worked for 0s"],
    [undefined, "Worked"], [null, "Worked"], [NaN, "Worked"], [-1, "Worked"],
  ])("shows only valid recorded duration %s", (wallMs, label) => {
    const content = [part("file_read", SUCCESS), part("run_command", SUCCESS)];
    expect(toolGroupActivity(content, [0, 1], false, wallMs).label).toBe(`${label} · 1 tool, 1 command`);
  });
});

function part(toolName: string, state?: Exclude<(typeof CELL_STATE)[keyof typeof CELL_STATE], "running" | "settled" | "recovered">): Extract<MessageState["content"][number], {type: "tool-call"}> {
  return {type: "tool-call", toolCallId: toolName, toolName, args: {path: "a.ts"}, argsText: '{"path":"a.ts"}',
    ...(state === undefined ? {} : {result: {status: state, exitCode: toolName === "run_command" && state === CELL_STATE.SUCCEEDED ? 0 : undefined}})};
}

it("retains an unknown command outcome in the collapsed work group", () => {
  const call = {...part("run_command"), result: {status: "succeeded", outputHead: leftRunning(231)}};
  expect(toolGroupActivity([call], [0], false).state).toBe(CELL_STATE.SETTLED);
});

it("says a command left running was started, and names no exit it never saw", () => {
  const started = receiptActivity(TOOL_NAME.RUN_COMMAND, {command_line: "bun run dev"}, CELL_STATE.SETTLED, {status: SUCCESS, outputHead: leftRunning(231)});
  expect(started).toMatchObject({label: "Started command", target: "bun run dev", sessionOpen: true});
  const other = receiptActivity(TOOL_NAME.RUN_COMMAND, {command_line: "bun run dev"}, CELL_STATE.SETTLED, {status: SUCCESS, outputHead: "Ready"});
  expect(other.sessionOpen).toBeUndefined();
});

it.each([
  ["a kill", "Killed process 31", CELL_STATE.SUCCEEDED], ["an input", "Sent 2 bytes to process 31", CELL_STATE.SUCCEEDED],
  ["a list", '{"processes":[]}', CELL_STATE.SUCCEEDED], ["a status", '{"process_id":31,"status":"running"}', CELL_STATE.SETTLED],
])("takes %s at its word", (_call, outputHead, state) => {
  expect(recordedToolState(TOOL_NAME.MANAGE_PROCESS, {status: SUCCESS, outputHead}, false)).toBe(state);
});

it("honors a nonzero process exit even when the tool returned its output successfully", () => {
  expect(recordedToolState(TOOL_NAME.SHELL, {status: SUCCESS, exitCode: 9}, false)).toBe(CELL_STATE.FAILED);
});

it.each(["file_read", "git", "run_command", "web_fetch", "http_request", "mcp__docs__lookup", "memory_recall"])(
  "recognizes a later %s success outside the original group without hiding the final blocker", name => {
    const failed = {...part(name, CELL_STATE.FAILED), toolCallId: "earlier"};
    const success = {...part(name, SUCCESS), toolCallId: "later"};
    const blocked = {...part("propose_change", CELL_STATE.FAILED), toolCallId: "blocked"};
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

it.each([
  ["file_read", "ENOENT: /private", "File not found"],
  ["http_request", "HTTP 401 Unauthorized", "HTTP 401"],
  ["mcp__mail__send", "Invalid parameter recipient", "Invalid parameter"],
  ["git", "private detail", "Recovered"],
])("limits %s recovered notes to safe explanations", (name, outputHead, note) => {
  const outcome = {status: CELL_STATE.FAILED, outputHead};
  expect(receiptActivity(name, {}, CELL_STATE.RECOVERED, outcome).note).toBe(note);
});

it("keeps policy refusals amber and distinguishes a pending outcome from recovery", () => {
  const result = {status: CELL_STATE.FAILED, outputHead: "[shared_memory_not_granted] private"};
  const content = [{...part("mcp__memory__put"), result}];
  const live = turnToolStates(content, "received", true);
  expect(toolGroupActivity(content, [0], true, null, undefined, live)).toMatchObject({label: "Tool results", state: CELL_STATE.SETTLED});
  const overrides = turnToolStates(content, "processed", false);
  expect(toolGroupActivity(content, [0], false, null, undefined, overrides).state).toBe(CELL_STATE.ATTENTION);
  expect(receiptActivity("mcp__memory__put", {}, CELL_STATE.ATTENTION, result).note).toBe("Shared memory access not granted");
  expect(receiptActivity("shell", {}, CELL_STATE.ATTENTION, {exitCode: 2}).note).toBe("Exit 2");
  expect(receiptActivity("file_write", {}, CELL_STATE.ATTENTION, undefined).note).toBe("Needs attention");
});
