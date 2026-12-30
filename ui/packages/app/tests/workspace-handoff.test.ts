import { AssertionError } from "node:assert";
import { createHash } from "node:crypto";
import { expect, it } from "vitest";
import { githubSubscription } from "@fleet-fixtures/github-subscription";
import { sandboxWorkflowPrompt, verifySandboxWorkflow } from "@fleet-fixtures/sandbox-workflow";
import { verifyWorkspaceHandoff } from "@fleet-fixtures/workspace-handoff";

const FILE = "handoff.txt";
const COMMAND = "sha256sum " + FILE;
const faults = ["none", "wrong bytes", "missing read", "failed tool", "same fleet", "same turn", "rewrite"] as const;

it.each(faults)("grades independent fleet handoffs with %s", async fault => {
  const attempt = verifyWorkspaceHandoff(async (name, message) => {
    const marker = message.match(/"([a-f0-9-]+)-draft"/u)?.[1];
    if (!marker) throw new Error("Missing per-fleet nonce");
    const expected = marker + "-ready";
    const digest = createHash("sha256").update(expected + "\n").digest("hex");
    const command = {
      name: "run_command", arguments: {command_line: COMMAND},
      status: "succeeded", exit_code: 0, output_head: digest + "  " + FILE,
    };
    const file = (tool: string) => ({name: tool, arguments: {path: FILE}, status: "succeeded"});
    const first = {turn_id: name, tool_calls: {calls: [file("file_write"), file("file_edit"), command]}};
    return {id: fault === "same fleet" ? "shared" : name, first, resume: async followUp => {
      expect(followUp).not.toContain(marker);
      expect(followUp).not.toContain(digest);
      const read = {...file("file_read"), output_head: expected, status: fault === "failed tool" ? "failed" : "succeeded"};
      const check = {
        ...command,
        arguments: {command_line: fault === "rewrite" ? "touch handoff.txt && " + COMMAND : COMMAND},
        output_head: fault === "wrong bytes" ? "different" : command.output_head,
      };
      const calls = fault === "missing read" ? [check] : [read, check];
      return {turn_id: fault === "same turn" ? name : name + "-next", tool_calls: {calls}};
    }};
  });
  if (fault === "none") return expect(attempt).resolves.toBeUndefined();
  const reasons = {
    "wrong bytes": "the original file bytes must match the local digest",
    "missing read": "unexpected tool order or extra side effects",
    "failed tool": "every handoff tool must succeed",
    "same fleet": "distinct fleet IDs",
    "same turn": "one new turn per message",
    rewrite: "the checksum command must only read the file",
  };
  const failure: unknown = await attempt.catch((error: unknown) => error);
  const parallel = fault !== "same fleet" && fault !== "same turn";
  if (parallel) expect(failure).toBeInstanceOf(AggregateError);
  const errors = failure instanceof AggregateError ? failure.errors : [failure];
  expect(errors).toHaveLength(parallel ? 2 : 1);
  for (const error of errors) {
    expect(error).toBeInstanceOf(AssertionError);
    expect(error).toHaveProperty("message", expect.stringContaining(reasons[fault]));
  }
});

it("requests only the sandbox repository when subscribing to GitHub", () => {
  const repository = "example/sandbox";
  const body = githubSubscription(repository, "main").split("\n").find(line => line.startsWith("{"));
  expect(JSON.parse(body ?? "null")).toEqual({
    kind: "app_event", source: "github", repositories: [repository], events: ["pull_request", "issue_comment"],
  });
});

it("requires the same worker for input and shutdown and reads the patched file", () => {
  const line = "worker fixture";
  const prompt = sandboxWorkflowPrompt(FILE, line);
  const tools = ["update_plan", "file_write", "file_edit", "apply_patch", "file_read", "run_command"]
    .map(name => ({name, status: "succeeded", arguments: {}, output_head: line + "\nStatus: verified", exit_code: 0}));
  const git = {name: "git", status: "succeeded", arguments: {args: ["commit", "-m", "record restore receipt"]}, exit_code: 0};
  const worker = {name: "run_command", status: "succeeded", arguments: {command_line: "sh worker.sh"},
    output_head: "Process running in background with process_id 0."};
  const calls = [...tools, git, worker];
  const actions = ["list", "status", "send_input", "kill"].map(action => ({
    name: "manage_process", status: "succeeded", arguments: {action, process_id: 0},
  }));
  for (const call of [...calls, ...actions]) expect(prompt).toContain(call.name);
  verifySandboxWorkflow([...calls, ...actions], line);
  const init = {...git, arguments: {args: ["init"]}};
  expect(() => verifySandboxWorkflow([...tools, init, worker, ...actions], line)).toThrow("missing successful git commit");
  expect(() => verifySandboxWorkflow([...tools, {...git, exit_code: 1}, worker, ...actions], line)).toThrow("missing successful git commit");
  expect(() => verifySandboxWorkflow([...tools, git, ...actions], line)).toThrow("missing background worker launch");
  const other = {...worker, output_head: "Process running in background with process_id 1."};
  expect(() => verifySandboxWorkflow([...tools, git, other, ...actions], line)).toThrow("missing worker status");
  const mismatched = actions.map(call => call.arguments.action === "kill"
    ? {...call, arguments: {action: "kill", process_id: 1}} : call);
  expect(() => verifySandboxWorkflow([...calls, ...mismatched], line)).toThrow("missing worker kill");
  expect(() => verifySandboxWorkflow([...calls, ...actions], "other")).toThrow("missing edited receipt");
  expect(() => verifySandboxWorkflow([...calls.slice(1), ...actions], line)).toThrow("missing successful update_plan");
});
