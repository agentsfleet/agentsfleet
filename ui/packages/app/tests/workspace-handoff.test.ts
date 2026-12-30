import { createHash } from "node:crypto";
import { expect, it } from "vitest";
import { githubSubscription } from "../../../../tests/fixtures/fleets/github-subscription";
import { verifyWorkspaceHandoff } from "../../../../tests/fixtures/fleets/workspace-handoff";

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
  if (fault === "none") await expect(attempt).resolves.toBeUndefined();
  else await expect(attempt).rejects.toThrow();
});

it("requests only the sandbox repository when subscribing to GitHub", () => {
  const repository = "example/sandbox";
  const body = githubSubscription(repository, "main").split("\n").find(line => line.startsWith("{"));
  expect(JSON.parse(body ?? "null")).toEqual({
    kind: "app_event", source: "github", repositories: [repository], events: ["pull_request", "issue_comment"],
  });
});
