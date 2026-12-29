import { expect, test } from "bun:test";
import { runCli } from "../src/cli.ts";

async function run(args: ReadonlyArray<string>) {
  let stdout = "";
  let stderr = "";
  const code = await runCli(args, {
    stdout: {write: (chunk: string) => { stdout += chunk; return true; }, isTTY: false},
    stderr: {write: (chunk: string) => { stderr += chunk; return true; }, isTTY: false},
    env: {NO_COLOR: "1"},
  });
  return {code, stdout, stderr};
}

// Shell completion is offered because a generated script is scoped
// to the credential that generated it.
test.each([{command: []}, {command: ["platform"]}])("offers scoped completions in help for %j", async ({command}) => {
  const result = await run([...command, "--help"]);
  expect(result.code).toBe(0);
  expect(result.stdout).toContain("--completions");
  expect(result.stdout).toContain("--help");
  expect(result.stdout).toContain("--version");
});
