import { describe, test, expect } from "bun:test";
import { runCli, VERSION } from "../src/cli.ts";
import { bufferStream } from "./helpers-cli-state.ts";

describe("help output", () => {
  // `--device-auth` and `--no-input` are login's, not the program's: they are read
  // by exactly one command, and a flag cannot be declared on both a parent and
  // a child — the parent would claim it and the child's copy would never fire.
  // So they are listed where they are read, and this asserts they are still
  // discoverable rather than quietly gone.
  test("login's own flags are listed on login", async () => {
    const out = bufferStream();
    const err = bufferStream();
    await runCli(["login", "--help"], {
      stdout: out.stream,
      stderr: err.stream,
      env: { ...process.env, NO_COLOR: "1" },
    });
    const output = out.read();
    expect(output).toContain("--no-input");
    expect(output).toContain("--device-auth");
  });
});

describe("version output", () => {
  test("--version --json suppresses banner", async () => {
    const out = bufferStream();
    const err = bufferStream();
    const code = await runCli(["--json", "--version"], {
      stdout: out.stream,
      stderr: err.stream,
      env: { ...process.env },
    });
    expect(code).toBe(0);
    const parsed = JSON.parse(out.read()) as { version: string };
    expect(parsed.version).toBe(VERSION);
  });
});
