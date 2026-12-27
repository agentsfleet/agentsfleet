// `schedule` spoke a private dialect: add where every other collection says
// create, rm where the rest says delete, and status where a single-resource
// read is called show — and that last one collided with the top-level status,
// which is a workspace read while this one takes two identifiers.

import { describe, test, expect } from "bun:test";

import { runCli } from "../src/cli.ts";
import { bufferStream, cliEnv } from "./helpers-cli-state.ts";

const RENAMED = [
  ["add", "create"],
  ["rm", "delete"],
  ["status", "show"],
] as const;

const help = async (argv: ReadonlyArray<string>) => {
  const out = bufferStream();
  const err = bufferStream();
  const code = await runCli([...argv], { stdout: out.stream, stderr: err.stream, env: cliEnv({}) });
  return { code, stdout: out.read(), stderr: err.read() };
};

describe("a refusal names a verb the parser accepts", () => {
  // The rename moved the verbs and left the usage lines behind, so a bad
  // identifier answered with `usage: agentsfleet fleet schedule rm ...` — a sentence
  // naming the one spelling the parser had just stopped accepting. A
  // suggestion that cannot be typed is worse than none: it costs the reader a
  // second failure to find out.
  const BAD_ID = "not-a-uuid";

  test.each([
    ["create", ["fleet", "schedule", "create", BAD_ID, "--cron", "* * * * *", "--message", "hi"]],
    ["list", ["fleet", "schedule", "list", BAD_ID]],
    ["update", ["fleet", "schedule", "update", BAD_ID, BAD_ID, "--message", "hi"]],
    ["delete", ["fleet", "schedule", "delete", BAD_ID, BAD_ID]],
    ["show", ["fleet", "schedule", "show", BAD_ID, BAD_ID]],
  ])("%s refuses a malformed id naming its own spelling", async (verb, argv) => {
    const { code, stderr } = await help(argv as ReadonlyArray<string>);
    expect(code).not.toBe(0);
    expect(stderr).toContain(`agentsfleet fleet schedule ${verb}`);
    for (const [retired] of RENAMED)
      expect(stderr).not.toContain(`agentsfleet fleet schedule ${retired}`);
  });
});
