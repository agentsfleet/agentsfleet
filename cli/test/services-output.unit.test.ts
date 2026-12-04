// Output service tests — every method exercised against a capturing
// stream pair so coverage hits 97%+ without relying on the dispatcher.

import { describe, test, expect } from "bun:test";
import { Effect, Layer } from "effect";
import {
  Output,
  outputFromStreamsLayer,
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

const provideEffect = async <A>(
  effect: Effect.Effect<A, never, Output>,
  layer: Layer.Layer<Output>,
): Promise<A> => Effect.runPromise(Effect.provide(effect, layer));

describe("Output service", () => {
  test("intro writes to stdout with leading newline", async () => {
    const { stdout, layer } = makeStreams();
    await provideEffect(
      Effect.gen(function* () {
        const o = yield* Output;
        yield* o.intro("hello");
      }),
      layer,
    );
    expect(stdout.toString()).toContain("hello");
    expect(stdout.toString()).toMatch(/^\n/);
  });
  test("info writes plain line to stdout", async () => {
    const { stdout, layer } = makeStreams();
    await provideEffect(
      Effect.gen(function* () {
        const o = yield* Output;
        yield* o.info("info-msg");
      }),
      layer,
    );
    expect(stdout.toString()).toContain("info-msg");
  });
  test("success writes to stdout", async () => {
    const { stdout, layer } = makeStreams();
    await provideEffect(
      Effect.gen(function* () {
        const o = yield* Output;
        yield* o.success("done");
      }),
      layer,
    );
    expect(stdout.toString()).toContain("done");
  });
  test("warn writes to stderr", async () => {
    const { stderr, layer } = makeStreams();
    await provideEffect(
      Effect.gen(function* () {
        const o = yield* Output;
        yield* o.warn("careful");
      }),
      layer,
    );
    expect(stderr.toString()).toContain("careful");
  });
  test("error writes to stderr with 'error:' prefix", async () => {
    const { stderr, layer } = makeStreams();
    await provideEffect(
      Effect.gen(function* () {
        const o = yield* Output;
        yield* o.error("boom");
      }),
      layer,
    );
    expect(stderr.toString()).toContain("error:");
    expect(stderr.toString()).toContain("boom");
  });
  test.each([[true, false], [false, true]] as const)("uses each stream's terminal colors (%s, %s)", async (stdoutTty, stderrTty) => {
    const {stdout, stderr, layer} = makeStreams(false, {TERM: "xterm-256color"});
    stdout.isTTY = stdoutTty;
    stderr.isTTY = stderrTty;
    await provideEffect(Effect.gen(function* () {
      const output = yield* Output;
      yield* output.success("Done");
      yield* output.warn("Check the runner");
      yield* output.error("Runner unreachable", {fields: {suggestion: "Check the connection"}});
    }), layer);
    expect(stdout.toString()).toBe(stdoutTty ? "\u001b[38;5;78m✓\u001b[0m Done\n" : "✓ Done\n");
    const [warning, error, suggestion] = stderr.toString().trimEnd().split("\n");
    expect(warning).toContain("Check the runner");
    expect(error).toContain("error: Runner unreachable");
    expect(suggestion).toContain("Check the connection");
    for (const line of [warning, error, suggestion]) expect(line?.includes("\u001b[")).toBe(stderrTty);
  });
  test("outro writes to stdout", async () => {
    const { stdout, layer } = makeStreams();
    await provideEffect(
      Effect.gen(function* () {
        const o = yield* Output;
        yield* o.outro("bye");
      }),
      layer,
    );
    expect(stdout.toString()).toContain("bye");
  });
  test("printJson emits JSON to stdout", async () => {
    const { stdout, layer } = makeStreams();
    await provideEffect(
      Effect.gen(function* () {
        const o = yield* Output;
        yield* o.printJson({ ok: true, n: 42 });
      }),
      layer,
    );
    expect(stdout.toString()).toContain("\"ok\": true");
    expect(stdout.toString()).toContain("\"n\": 42");
  });
  test("printJsonErr emits JSON to stderr", async () => {
    const { stderr, layer } = makeStreams();
    await provideEffect(
      Effect.gen(function* () {
        const o = yield* Output;
        yield* o.printJsonErr({ error: "x" });
      }),
      layer,
    );
    expect(stderr.toString()).toContain("\"error\": \"x\"");
  });
  test("printKeyValue formats aligned key/value pairs", async () => {
    const { stdout, layer } = makeStreams();
    await provideEffect(
      Effect.gen(function* () {
        const o = yield* Output;
        yield* o.printKeyValue({ short: "x", longer_key: "y" });
      }),
      layer,
    );
    const text = stdout.toString();
    expect(text).toContain("short");
    expect(text).toContain("longer_key");
    expect(text).toContain("x");
    expect(text).toContain("y");
  });
  test("printKeyValue strips terminal controls on the command-facing path", async () => {
    const { stdout, layer } = makeStreams();
    await provideEffect(
      Effect.gen(function* () {
        const o = yield* Output;
        yield* o.printKeyValue({
          workspace_id: "ws-safe",
          name: "line\nbreak\u001b[31m\u0085",
        });
      }),
      layer,
    );
    const text = stdout.toString();
    expect(text).not.toContain("\u001b");
    expect(text).not.toContain("\u0085");
    expect(text).toContain("line break [31m ");
  });
  test("printSection writes a section header", async () => {
    const { stdout, layer } = makeStreams();
    await provideEffect(
      Effect.gen(function* () {
        const o = yield* Output;
        yield* o.printSection("Authentication");
      }),
      layer,
    );
    expect(stdout.toString()).toContain("Authentication");
  });
  // printTable's live closure (output.ts:83-86) is otherwise only reached
  // through stubbed Output layers in the command tests — every dispatcher
  // test swaps in `printTable: () => Effect.void`. Drive it through the
  // real makeStdioOutput shape so the renderer closure is counted.
  test("printTable renders columns and rows to stdout", async () => {
    const { stdout, layer } = makeStreams();
    await provideEffect(
      Effect.gen(function* () {
        const o = yield* Output;
        yield* o.printTable(
          [
            { label: "Name", key: "name" },
            { label: "ID", key: "id" },
          ],
          [
            { name: "alpha", id: "ws-1" },
            { name: "beta", id: "ws-2" },
          ],
        );
      }),
      layer,
    );
    const text = stdout.toString();
    expect(text).toContain("Name");
    expect(text).toContain("alpha");
    expect(text).toContain("ws-2");
  });
});
