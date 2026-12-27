// Unit tests for src/program/banner.ts — printVersion.

import { describe, test, expect } from "bun:test";
import { makeBufferStream } from "./helpers.ts";
import { cliEnv } from "./helpers-cli-state.ts";
import { printVersion } from "../src/program/banner.ts";
import { runCli, VERSION } from "../src/cli.ts";

// ── helpers — no magic, no copy-paste ─────────────────────────────────────────

/** Simulate a TTY stream by setting isTTY = true on the underlying writable. */
function makeTtyBufferStream(): ReturnType<typeof makeBufferStream> {
  const b = makeBufferStream();
  b.stream.isTTY = true;
  return b;
}

/** Strip all ANSI escape sequences from a string for plain-text assertions. */
function stripAnsi(str: string): string {
  return str.replace(/\x1b\[[0-9;]*m/g, "");
}

// ── constants guard — pin strings that appear in both code paths ──────────────
const COLOR_ENV = { TERM: "xterm-256color" };

// ── printVersion (the new replacement for printBanner) ────────────────────────

describe("printVersion — happy path", () => {
  test("color mode writes a single-line version string", () => {
    const out = makeTtyBufferStream();
    printVersion(out.stream, VERSION, {});
    const lines = out.read().split("\n").filter((l) => l !== "");
    expect(lines.length).toBe(1);
    expect(stripAnsi(lines[0] ?? "")).toContain(`agentsfleet`);
    expect(stripAnsi(lines[0] ?? "")).toContain(`v${VERSION}`);
  });

  test("noColor mode writes the exact plain version line", () => {
    const out = makeBufferStream();
    printVersion(out.stream, VERSION, { noColor: true });
    expect(out.read()).toBe(`agentsfleet v${VERSION}\n`);
  });

  test("jsonMode suppresses all output", () => {
    const out = makeBufferStream();
    printVersion(out.stream, VERSION, { jsonMode: true });
    expect(out.read()).toBe("");
  });
});

describe("printVersion — edge cases", () => {
  test("empty version still writes", () => {
    const out = makeBufferStream();
    printVersion(out.stream, "", { noColor: true });
    expect(out.read()).toBe("agentsfleet v\n");
  });
});

describe("printVersion — design-system regression guards", () => {
  test("color mode output contains pulse-cyan dot glyph", () => {
    const out = makeTtyBufferStream();
    printVersion(out.stream, VERSION, { env: COLOR_ENV });
    expect(out.read()).toContain("●");
  });
});

describe("--version — integration via runCli", () => {
  test("stderr stays clean for --version (TTY)", async () => {
    const out = makeBufferStream();
    const err = makeTtyBufferStream();
    const code = await runCli(["--version"], {
      stdout: out.stream,
      stderr: err.stream,
      env: cliEnv({ NO_COLOR: "1" }),
    });
    expect(code).toBe(0);
    expect(err.read()).toBe("");
  });
});

describe("ttyOnly flag — output fidelity via runCli", () => {
  test("--version --json stdout is parseable JSON with correct version", async () => {
    const out = makeBufferStream();
    await runCli(["--json", "--version"], {
      stdout: out.stream,
      stderr: makeBufferStream().stream,
      env: { ...process.env },
    });
    const parsed = JSON.parse(out.read());
    expect(parsed.version).toBe(VERSION);
  });

  test("--version NO_COLOR output has no ANSI on stdout", async () => {
    const out = makeBufferStream();
    await runCli(["--version"], {
      stdout: out.stream,
      stderr: makeBufferStream().stream,
      env: cliEnv({ NO_COLOR: "1" }),
    });
    expect(out.read()).not.toMatch(/\x1b\[/);
  });
});
