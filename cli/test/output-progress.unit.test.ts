import {expect, test} from "bun:test";
import {Effect, Layer} from "effect";
import {TestClock} from "effect/testing";
import {PassThrough} from "node:stream";
import {startProgress} from "../src/output/progress.ts";
import {resetCapabilityWarning} from "../src/output/capability.ts";
import {CliConfig, resolveCliConfig} from "../src/services/config.ts";
import {HttpClient, httpClientWithProgressLayer} from "../src/services/http-client.ts";
import {makeStdioOutput, Output, OUTPUT_FORMAT} from "../src/services/output.ts";
import {asFetchImpl} from "./helpers.ts";
import {outputDouble} from "./helpers-output-double.ts";

test("returns the accepted HTTP write when the terminal animation fails", async () => {
  const draw = Promise.withResolvers<void>();
  const signal = Promise.withResolvers<AbortSignal | null | undefined>();
  const config = {...resolveCliConfig(), apiUrl: "https://api.example.test",
    fetchImpl: asFetchImpl(async (_url, init) => {
      signal.resolve(init?.signal);
      await draw.promise;
      await new Promise<void>(resolve => setImmediate(resolve));
      return Response.json({accepted: true});
    })};
  const output = {...outputDouble({stdoutIsTty: true}), progress: () => Effect.sync(() => {
    draw.resolve();
    throw new Error("Terminal disconnected");
  })};
  const layer = httpClientWithProgressLayer.pipe(Layer.provide(Layer.merge(
    Layer.succeed(CliConfig, config), Layer.succeed(Output, output),
  )));
  const result = await Effect.runPromise(Effect.gen(function* () {
    const client = yield* HttpClient;
    return yield* client.request({path: "/fixture", method: "POST", body: {accepted: true}});
  }).pipe(Effect.provide(layer)));
  expect(result).toEqual({accepted: true});
  expect((await signal.promise)?.aborted).toBe(false);
});

test("the spinner advances while waiting and clears its line on completion", async () => {
  const chunks: string[] = [];
  await Effect.runPromise(Effect.scoped(Effect.gen(function* () {
    yield* startProgress({isTTY: true, columns: 40, write: text => chunks.push(text)}, "Contacting platform…", true, {});
    yield* TestClock.adjust(300);
    expect(chunks[0]).toBe("\r⠃ Contacting platform…");
    expect(chunks[1]).toBe("\r⠉ Contacting platform…");
  })).pipe(Effect.provide(TestClock.layer())));
  expect(chunks.at(-1)).toBe(`\r${" ".repeat("⠃ Contacting platform…".length)}\r`);
  const writes = chunks.length;
  await Bun.sleep(300);
  expect(chunks).toHaveLength(writes);
});

test("streamed tool activity clears the runner wait before writing and owns the line until the reply settles", async () => {
  const stdout = Object.assign(new PassThrough(), {isTTY: true, columns: 80});
  const stderr = Object.assign(new PassThrough(), {isTTY: true, columns: 80});
  const chunks: string[] = [];
  for (const stream of [stdout, stderr]) stream.on("data", bytes => chunks.push(String(bytes)));
  const output = makeStdioOutput({stdout, stderr, format: OUTPUT_FORMAT.text, env: {NO_COLOR: "1"}});
  await Effect.runPromise(Effect.scoped(Effect.gen(function* () {
    yield* output.progress("Waiting for a runner");
    yield* output.info("[tool] update_plan starting");
    yield* TestClock.adjust(330);
    if (output.write) yield* output.write("Final reply:\nChecked.\n");
  })).pipe(Effect.provide(TestClock.layer())));
  expect(chunks).toEqual([
    "\r⠃ Waiting for a runner", `\r${" ".repeat("⠃ Waiting for a runner".length)}\r`,
    "[tool] update_plan starting\n", "Final reply:\nChecked.\n",
  ]);
});

test("a slow request shares the outer command's progress line", async () => {
  const chunks: string[] = [];
  const stream = {isTTY: true, columns: 80, write: (text: string) => chunks.push(text)};
  await Effect.runPromise(Effect.scoped(Effect.gen(function* () {
    yield* startProgress(stream, "Waiting for the fleet to reply", true, {});
    yield* Effect.scoped(startProgress(stream, "Waiting for agentsfleet…", true, {}));
    expect(chunks).toEqual(["\r⠃ Waiting for the fleet to reply"]);
  })));
  expect(chunks.at(-1)).toBe(`\r${" ".repeat("⠃ Waiting for the fleet to reply".length)}\r`);
  await Effect.runPromise(Effect.scoped(startProgress(stream, "Waiting for agentsfleet…", true, {})));
  expect(chunks).toContain("\r⠃ Waiting for agentsfleet…");
});

test.each([{AGENTSFLEET_REDUCED_MOTION: "1"}, {CI: "true"}, {TERM: "dumb"}])("shows a static status when animation is disabled by %j", async env => {
  const chunks: string[] = [];
  await Effect.runPromise(Effect.scoped(startProgress({isTTY: true, write: text => chunks.push(text)}, "Contacting platform…", true, env)));
  expect(chunks).toEqual(["Contacting platform…\n"]);
});

test.each([12, "⠃ Contacting platform…".length])("uses static progress when the terminal is only %s columns wide", async columns => {
  const chunks: string[] = [];
  await Effect.runPromise(Effect.scoped(startProgress({isTTY: true, columns, write: text => chunks.push(text)}, "Contacting platform…", true, {})));
  expect(chunks).toEqual(["Contacting platform…\n"]);
});

test.each([{}, {NO_COLOR: "1"}])("colors the spinner through the shared palette and honors %j", async env => {
  const chunks: string[] = [];
  await Effect.runPromise(Effect.scoped(startProgress({isTTY: true, write: text => chunks.push(text)}, "Orbit", true, {TERM: "xterm-256color", ...env})));
  expect(chunks[0]).toBe(env.NO_COLOR ? "\r⠃ Orbit" : "\r\u001b[38;5;79m⠃\u001b[0m Orbit");
});

test("keeps the basic-color fallback notice on the invocation's stream", async () => {
  resetCapabilityWarning();
  const chunks: string[] = [];
  await Effect.runPromise(Effect.scoped(startProgress({isTTY: true, write: text => chunks.push(text)}, "Orbit", true, {TERM: "vt100"})));
  expect(chunks[0]).toBe("note: terminal advertises <256 colors; using basic palette\n");
  expect(chunks[1]).toBe("\r\u001b[36m⠃\u001b[0m Orbit");
});

test.each([[false, true], [true, false], [true, undefined]] as const)("stays silent when disabled or redirected (enabled: %s, terminal: %s)", async (enabled, tty) => {
  const chunks: string[] = [];
  const stream = {write: (text: string) => chunks.push(text), ...(tty === undefined ? {} : {isTTY: tty})};
  await Effect.runPromise(Effect.scoped(startProgress(stream, "Contacting platform…", enabled, {})));
  expect(chunks).toEqual([]);
});

test.each([["failure", Effect.fail("Refused")], ["cancellation", Effect.interrupt]] as const)("releases the animation on request %s", async (_, outcome) => {
  const chunks: string[] = [];
  const result = await Effect.runPromiseExit(Effect.scoped(Effect.gen(function* () {
    yield* startProgress({isTTY: true, write: text => chunks.push(text)}, "Contacting platform…", true, {});
    yield* outcome;
  })));
  expect(result._tag).toBe("Failure");
  expect(chunks[0]).toBe("\r⠃ Contacting platform…");
  expect(chunks.at(-1)).toMatch(/^\r +\r$/);
  const writes = chunks.length;
  await Bun.sleep(300);
  expect(chunks).toHaveLength(writes);
});

test.each([false, true])("releases a status line that reflows after the terminal narrows (%s)", async redraw => {
  const chunks: string[] = [];
  const stream = {isTTY: true, columns: 80, write: (text: string) => chunks.push(text)};
  await Effect.runPromise(Effect.scoped(Effect.gen(function* () {
    yield* startProgress(stream, "Waiting for agentsfleet…", true, {});
    stream.columns = 20;
    if (redraw) yield* Effect.sleep(300);
  })));
  expect(chunks).toEqual(["\r⠃ Waiting for agentsfleet…", "\r\n"]);
});

test("returns to the first frame after one cycle", async () => {
  const chunks: string[] = [];
  await Effect.runPromise(Effect.scoped(Effect.gen(function* () {
    yield* startProgress({isTTY: true, columns: 80, write: text => chunks.push(text)}, "Working", true, {});
    yield* TestClock.adjust(880);
  })).pipe(Effect.provide(TestClock.layer())));
  expect(chunks.slice(0, 9)).toEqual(Array.from("⠃⠉⠘⠰⢠⣀⡄⠆⠃", frame => `\r${frame} Working`));
});
