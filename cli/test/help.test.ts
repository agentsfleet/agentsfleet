import { describe, test, expect } from "bun:test";
import { runCli, VERSION } from "../src/cli.ts";
import { bufferStream, cliEnv, withFreshStateDir } from "./helpers-cli-state.ts";

describe("help output", () => {
  test("--help output contains all user commands", async () => {
    await withFreshStateDir(async () => {
      const out = bufferStream();
      const err = bufferStream();
      const code = await runCli(["--help"], {
        stdout: out.stream,
        stderr: err.stream,
        env: cliEnv({ NO_COLOR: "1" }),
      });
      expect(code).toBe(0);
      const output = out.read();
      // Top-level --help lists the commands + groups (nested subcommands like
      // `workspace create` live under `agentsfleet workspace --help`).
      expect(output).toContain("login");
      expect(output).toContain("logout");
      expect(output).toContain("workspace");
      expect(output).toContain("doctor");
      expect(output).not.toContain("run status");
      expect(output).not.toContain("runs list");
      expect(output).not.toContain("spec init");
      expect(output).not.toContain("specs sync");
      expect(output).not.toContain("workspace upgrade-scale");
    });
  });

  test("--help points to the configuration docs for env vars", async () => {
    const out = bufferStream();
    const err = bufferStream();
    await runCli(["--help"], {
      stdout: out.stream,
      stderr: err.stream,
      env: { ...process.env, NO_COLOR: "1" },
    });
    const output = out.read();
    expect(output).toContain("Environment variables:");
    expect(output).toContain("https://docs.agentsfleet.net/cli/configuration");
  });

  test("--help shows the flags that really are global", async () => {
    const out = bufferStream();
    const err = bufferStream();
    await runCli(["--help"], {
      stdout: out.stream,
      stderr: err.stream,
      env: { ...process.env, NO_COLOR: "1" },
    });
    const output = out.read();
    expect(output).toContain("--json");
    expect(output).toContain("--api");
    expect(output).toContain("--version");
  });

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
    expect(output).not.toContain("--no-open");
  });

  test("login refuses the retired --no-open option before starting sign-in", async () => {
    const out = bufferStream();
    const err = bufferStream();
    const code = await runCli(["login", "--no-open"], {
      stdout: out.stream,
      stderr: err.stream,
      env: cliEnv({ NO_COLOR: "1" }),
    });
    expect(code).not.toBe(0);
    expect(err.read()).toContain("UNKNOWN_OPTION");
    expect(out.read()).not.toContain("verification_url");
  });

  test("--help output stays within 80 columns wide", async () => {
    // The CLI is the highest-frequency, lowest-stakes brand surface.
    // Help text must not assume a wide terminal — wraps fit ≤80 cols.
    const out = bufferStream();
    const err = bufferStream();
    await runCli(["--help"], {
      stdout: out.stream,
      stderr: err.stream,
      env: { ...process.env, NO_COLOR: "1" },
    });
    const overflow = out.read()
      .split("\n")
      .filter((line) => line.length > 80);
    expect(overflow).toEqual([]);
  });
});

describe("version output", () => {
  test("--version shows banner", async () => {
    const out = bufferStream();
    const err = bufferStream();
    const code = await runCli(["--version"], {
      stdout: out.stream,
      stderr: err.stream,
      env: { ...process.env },
    });
    expect(code).toBe(0);
    expect(out.read()).toContain(`agentsfleet v${VERSION}`);
  });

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

  test("--version with NO_COLOR shows plain text", async () => {
    const out = bufferStream();
    const err = bufferStream();
    const code = await runCli(["--version"], {
      stdout: out.stream,
      stderr: err.stream,
      env: { ...process.env, NO_COLOR: "1" },
    });
    expect(code).toBe(0);
    const output = out.read();
    expect(output).toContain(`agentsfleet v${VERSION}`);
  });
});
