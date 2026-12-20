// Output service tests — every method exercised against a capturing
// stream pair so coverage hits 97%+ without relying on the dispatcher.

import { describe, test, expect } from "bun:test";
import { Effect, Layer } from "effect";
import {
  Output,
  outputFromStreamsLayer,
  type OutputShape,
} from "../src/services/output.ts";
import { cliConfigFromValuesLayer } from "../src/services/config.ts";

class BufStream {
  readonly chunks: string[] = [];
  isTTY = false;
  write(chunk: string | Uint8Array): boolean {
    this.chunks.push(typeof chunk === "string" ? chunk : Buffer.from(chunk).toString());
    return true;
  }
  end(): void {}
  toString(): string {
    return this.chunks.join("");
  }
}

// The output layer reads its register off CliConfig, so the harness provides
// one. `jsonMode: false` keeps every existing assertion in the text register
// they were written against.
const makeStreams = (
  jsonMode = false,
  env = process.env,
): { stdout: BufStream; stderr: BufStream; layer: Layer.Layer<Output> } => {
  const stdout = new BufStream();
  const stderr = new BufStream();
  const layer = outputFromStreamsLayer({
    stdout: stdout as unknown as NodeJS.WritableStream,
    stderr: stderr as unknown as NodeJS.WritableStream,
  }, env).pipe(Layer.provide(cliConfigFromValuesLayer({ jsonMode })));
  return { stdout, stderr, layer };
};

const runOutput = async (
  fn: (o: OutputShape) => Effect.Effect<void>,
  opts: { jsonMode?: boolean; env?: NodeJS.ProcessEnv; stdoutTty?: boolean; stderrTty?: boolean } = {},
) => {
  const { stdout, stderr, layer } = makeStreams(opts.jsonMode ?? false, opts.env ?? process.env);
  if (opts.stdoutTty !== undefined) stdout.isTTY = opts.stdoutTty;
  if (opts.stderrTty !== undefined) stderr.isTTY = opts.stderrTty;
  await Effect.runPromise(
    Effect.provide(
      Effect.gen(function* () {
        const o = yield* Output;
        yield* fn(o);
      }),
      layer,
    ),
  );
  return { stdout: stdout.toString(), stderr: stderr.toString() };
};

describe("Output service", () => {
  test.each([
    {
      label: "intro writes to stdout with leading newline",
      invoke: (o: OutputShape) => o.intro("hello"),
      stream: "stdout" as const,
      expected: ["hello"],
      pattern: /^\n/ as RegExp | null,
    },
    {
      label: "info writes plain line to stdout",
      invoke: (o: OutputShape) => o.info("info-msg"),
      stream: "stdout" as const,
      expected: ["info-msg"],
      pattern: null,
    },
    {
      label: "success writes to stdout",
      invoke: (o: OutputShape) => o.success("done"),
      stream: "stdout" as const,
      expected: ["done"],
      pattern: null,
    },
    {
      label: "warn writes to stderr",
      invoke: (o: OutputShape) => o.warn("careful"),
      stream: "stderr" as const,
      expected: ["careful"],
      pattern: null,
    },
    {
      label: "error writes to stderr with 'error:' prefix",
      invoke: (o: OutputShape) => o.error("boom"),
      stream: "stderr" as const,
      expected: ["error:", "boom"],
      pattern: null,
    },
    {
      label: "outro writes to stdout",
      invoke: (o: OutputShape) => o.outro("bye"),
      stream: "stdout" as const,
      expected: ["bye"],
      pattern: null,
    },
    {
      label: "printJson emits JSON to stdout",
      invoke: (o: OutputShape) => o.printJson({ ok: true, n: 42 }),
      stream: "stdout" as const,
      expected: ['"ok": true', '"n": 42'],
      pattern: null,
    },
    {
      label: "printJsonErr emits JSON to stderr",
      invoke: (o: OutputShape) => o.printJsonErr({ error: "x" }),
      stream: "stderr" as const,
      expected: ['"error": "x"'],
      pattern: null,
    },
    {
      label: "printKeyValue formats aligned key/value pairs",
      invoke: (o: OutputShape) => o.printKeyValue({ short: "x", longer_key: "y" }),
      stream: "stdout" as const,
      expected: ["short", "longer_key", "x", "y"],
      pattern: null,
    },
    {
      label: "printSection writes a section header",
      invoke: (o: OutputShape) => o.printSection("Authentication"),
      stream: "stdout" as const,
      expected: ["Authentication"],
      pattern: null,
    },
  ])("$label", async ({ invoke, stream, expected, pattern }) => {
    const out = await runOutput(invoke);
    const text = out[stream];
    for (const piece of expected) expect(text).toContain(piece);
    if (pattern !== null) expect(text).toMatch(pattern);
  });

  test.each([[true, false], [false, true]] as const)("uses each stream's terminal colors (%s, %s)", async (stdoutTty, stderrTty) => {
    const { stdout, stderr } = await runOutput(
      (output) =>
        Effect.gen(function* () {
          yield* output.success("Done");
          yield* output.warn("Check the runner");
          yield* output.error("Runner unreachable", { fields: { suggestion: "Check the connection" } });
        }),
      { env: { TERM: "xterm-256color" }, stdoutTty, stderrTty },
    );
    expect(stdout).toBe(stdoutTty ? "\u001b[38;5;78m✓\u001b[0m Done\n" : "✓ Done\n");
    const [warning, error, suggestion] = stderr.trimEnd().split("\n");
    expect(warning).toContain("Check the runner");
    expect(error).toContain("error: Runner unreachable");
    expect(suggestion).toContain("Check the connection");
    for (const line of [warning, error, suggestion]) expect(line?.includes("\u001b[")).toBe(stderrTty);
  });

  test("printKeyValue strips terminal controls on the command-facing path", async () => {
    const { stdout } = await runOutput((o) =>
      o.printKeyValue({
        workspace_id: "ws-safe",
        name: "line\nbreak\u001b[31m\u0085",
      }),
    );
    expect(stdout).not.toContain("\u001b");
    expect(stdout).not.toContain("\u0085");
    expect(stdout).toContain("line break [31m ");
  });

  // printTable's live closure (output.ts:83-86) is otherwise only reached
  // through stubbed Output layers in the command tests — every dispatcher
  // test swaps in `printTable: () => Effect.void`. Drive it through the
  // real makeStdioOutput shape so the renderer closure is counted.
  test("printTable renders columns and rows to stdout", async () => {
    const { stdout } = await runOutput((o) =>
      o.printTable(
        [
          { label: "Name", key: "name" },
          { label: "ID", key: "id" },
        ],
        [
          { name: "alpha", id: "ws-1" },
          { name: "beta", id: "ws-2" },
        ],
      ),
    );
    expect(stdout).toContain("Name");
    expect(stdout).toContain("alpha");
    expect(stdout).toContain("ws-2");
  });
});
