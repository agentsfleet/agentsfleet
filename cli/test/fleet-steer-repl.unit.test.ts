import { describe, expect, test } from "bun:test";
import { Cause, Effect, Exit, Layer, Option, Redacted } from "effect";
import { Readable, Writable } from "node:stream";
import { steerEffectFromArgs } from "../src/commands/fleet/steer.ts";
import { TURN_STATUS } from "../src/constants/turn-status.ts";
import { CliConfig } from "../src/services/config.ts";
import { Credentials } from "../src/services/credentials.ts";
import { HttpClient, type HttpRequestInput } from "../src/services/http-client.ts";
import { Output } from "../src/services/output.ts";
import { outputDouble } from "./helpers-output-double.ts";
import { Workspaces } from "../src/services/workspaces.ts";
import { ReplSignalEmitter, type ReplInputStream, type ReplOutputStream } from "../src/lib/repl.ts";
import type { StreamGetCallback } from "../src/lib/sse.ts";
import { SIGINT } from "../src/constants/signals.ts";
import { ValidationError } from "../src/errors/index.ts";
import { isValidId } from "../src/lib/id.ts";

const WS_ID = "0195b4ba-8d3a-7f13-8abc-000000000010";
const FLEET_ID = "0195b4ba-8d3a-7f13-8abc-000000000020";
const TOKEN = "test-token";
const TURN_ID = "1729874000000-0";
const API_URL = "https://api.test.local";
const DASHBOARD_URL = "https://dash.test.local";
const POST = "POST";
const REPL_EXIT_OK = 0;
const REPL_PLAIN_ERROR = "plain repl problem";
const REPL_REPORT_SUGGESTION = "report this with the command you ran";

type RunRepl = NonNullable<NonNullable<Parameters<typeof steerEffectFromArgs>[3]>["runRepl"]>;

interface Recorder {
  readonly requests: HttpRequestInput[];
  readonly stdout: string[];
  readonly stderr: string[];
  readonly streamSignals: AbortSignal[];
}

const streamFrom = (chunks: ReadonlyArray<string>, isTTY: boolean): ReplInputStream => {
  const stream = Readable.from(chunks) as ReplInputStream;
  Object.defineProperty(stream, "isTTY", { value: isTTY });
  return stream;
};

const nullOutput = (): ReplOutputStream =>
  new Writable({
    write(_chunk, _encoding, callback): void {
      callback();
    },
  }) as ReplOutputStream;

const makeRecorder = (): Recorder => ({
  requests: [],
  stdout: [],
  stderr: [],
  streamSignals: [],
});

const defaultReply = <T = unknown>(): T => ({ turn_id: TURN_ID } as T);

const testLayer = (
  rec: Recorder,
  reply: <T = unknown>(input: HttpRequestInput) => T = defaultReply,
) =>
  Layer.mergeAll(
    Layer.succeed(CliConfig, {
      apiUrl: API_URL,
      dashboardUrl: DASHBOARD_URL,
      accessToken: Option.none(),
      jsonMode: false,
      telemetryPosthogKey: "phc_test",
      telemetryPosthogHost: "https://us.i.posthog.com",
    }),
    Layer.succeed(Credentials, {
      getAccessToken: Effect.sync(() => Option.some(Redacted.make(TOKEN))),
      snapshot: Effect.sync(() => ({ accessToken: Option.some(Redacted.make(TOKEN)), refreshToken: Option.none(), expiresAt: null, issuer: null, clientId: null, savedAt: null, apiUrl: null })),
      saveAccessToken: () => Effect.void,
      clearAccessToken: Effect.void,
    }),
    Layer.succeed(Workspaces, {
      load: Effect.sync(() => ({ current_workspace_id: WS_ID, items: [] })),
      save: () => Effect.void,
    }),
    Layer.succeed(HttpClient, {
      request: <T = unknown>(input: HttpRequestInput) =>
        Effect.sync(() => {
          rec.requests.push(input);
          return reply<T>(input);
        }),
    }),
    Layer.succeed(Output, {
      ...outputDouble(),
      intro: (msg) => Effect.sync(() => rec.stdout.push(msg)),
      info: (msg) => Effect.sync(() => rec.stdout.push(msg)),
      success: (msg) => Effect.sync(() => rec.stdout.push(msg)),
      warn: (msg) => Effect.sync(() => rec.stderr.push(msg)),
      // Head and labelled fields together, as the block would print them.
      error: (msg, meta) => Effect.sync(() => rec.stderr.push([msg, ...Object.values(meta?.fields ?? {})].join("\n"))),
      outro: (msg) => Effect.sync(() => rec.stdout.push(msg)),
      printJson: (payload) => Effect.sync(() => rec.stdout.push(JSON.stringify(payload))),
      printJsonErr: (payload) => Effect.sync(() => rec.stderr.push(JSON.stringify(payload))),
    }),
  );

const completeStream = (rec: Recorder) =>
  async (
    _url: string,
    _headers: Record<string, string>,
    onEvent: StreamGetCallback,
    options?: { signal?: AbortSignal },
  ): Promise<void> => {
    if (options?.signal) rec.streamSignals.push(options.signal);
    onEvent({ id: null, type: "turn_complete", data: { turn_id: TURN_ID, status: TURN_STATUS.PROCESSED } });
  };

describe("steerEffectFromArgs REPL dispatch", () => {
  test("a typed prompt failure retains its actionable error", async () => {
    const rec = makeRecorder();
    const refusal = new ValidationError({ detail: "prompt input unavailable", suggestion: "reopen the terminal" });
    const runRepl: RunRepl = async () => { throw refusal; };
    const exit = await Effect.runPromiseExit(steerEffectFromArgs(FLEET_ID, undefined, { forceTty: true }, {
      stdin: streamFrom([], false), stdout: nullOutput(), runRepl,
    }).pipe(Effect.provide(testLayer(rec))));
    expect(Exit.isFailure(exit) && Option.getOrNull(Cause.findErrorOption(exit.cause))).toBe(refusal);
    expect(rec.requests).toEqual([]);
  });

  test("non-TTY without --tty reads stdin once and stays single-shot", async () => {
    const rec = makeRecorder();
    const effect = steerEffectFromArgs(
      FLEET_ID,
      undefined,
      {},
      { stdin: streamFrom(["howdy\n"], false), stdout: nullOutput(), streamGet: completeStream(rec) },
    ).pipe(Effect.provide(testLayer(rec)));

    const exit = await Effect.runPromiseExit(effect);
    expect(Exit.isSuccess(exit)).toBe(true);
    const postBodies = rec.requests.filter(request => request.method === POST).map(request => request.body as { message: string; operation_id: string });
    expect(postBodies.map((b) => b.message)).toEqual(["howdy"]);
    expect(isValidId(postBodies[0]?.operation_id ?? "")).toBe(true);
    expect(rec.requests.map(request => request.method ?? "GET")).toEqual([POST, "GET"]);
    expect(rec.requests[1]?.path).toBe(`/v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/turns/${TURN_ID}`);
    // Subscribe-first: even a single-shot turn opens its tail before the
    // POST, and the tail always carries an abort signal for close ownership.
    expect(rec.streamSignals).toHaveLength(1);
  });

  test("--tty forces prompt loop for piped stdin and exits on EOF", async () => {
    const rec = makeRecorder();
    const effect = steerEffectFromArgs(
      FLEET_ID,
      undefined,
      { forceTty: true },
      { stdin: streamFrom(["first\nsecond\n"], false), stdout: nullOutput(), streamGet: completeStream(rec) },
    ).pipe(Effect.provide(testLayer(rec)));

    const exit = await Effect.runPromiseExit(effect);
    expect(Exit.isSuccess(exit)).toBe(true);
    const postBodies = rec.requests.filter(request => request.method === POST).map(request => request.body as { message: string; operation_id: string });
    expect(postBodies.map((b) => b.message)).toEqual(["first", "second"]);
    expect(postBodies.every((b) => isValidId(b.operation_id))).toBe(true);
    expect(postBodies[0]?.operation_id).not.toBe(postBodies[1]?.operation_id);
    expect(rec.requests.map(request => request.method ?? "GET")).toEqual([POST, "GET", POST, "GET"]);
    expect(rec.requests.filter(request => request.method !== POST).map(request => request.path)).toEqual(
      Array(2).fill(`/v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/turns/${TURN_ID}`),
    );
    expect(rec.streamSignals).toHaveLength(2);
  });

  test("explicit message stays single-shot even when --tty is present", async () => {
    const rec = makeRecorder();
    const effect = steerEffectFromArgs(
      FLEET_ID,
      "explicit",
      { forceTty: true },
      { stdin: streamFrom(["ignored\n"], false), stdout: nullOutput(), streamGet: completeStream(rec) },
    ).pipe(Effect.provide(testLayer(rec)));

    const exit = await Effect.runPromiseExit(effect);
    expect(Exit.isSuccess(exit)).toBe(true);
    const postBodies = rec.requests.filter(request => request.method === POST).map(request => request.body as { message: string; operation_id: string });
    expect(postBodies.map((b) => b.message)).toEqual(["explicit"]);
    expect(isValidId(postBodies[0]?.operation_id ?? "")).toBe(true);
    expect(rec.requests.map(request => request.method ?? "GET")).toEqual([POST, "GET"]);
    expect(rec.requests[1]?.path).toBe(`/v1/workspaces/${WS_ID}/fleets/${FLEET_ID}/turns/${TURN_ID}`);
  });

  test("REPL turn failure is reported and later turns continue", async () => {
    const rec = makeRecorder();
    let replies = 0;
    const effect = steerEffectFromArgs(
      FLEET_ID,
      undefined,
      { forceTty: true },
      { stdin: streamFrom(["first\nsecond\n"], false), stdout: nullOutput(), streamGet: completeStream(rec) },
    ).pipe(Effect.provide(testLayer(rec, <T>() => {
      replies += 1;
      return (replies === 1 ? {} : { turn_id: TURN_ID }) as T;
    })));

    const exit = await Effect.runPromiseExit(effect);
    expect(Exit.isSuccess(exit)).toBe(true);
    const bodies = rec.requests
      .filter((request) => request.method === POST)
      .map((request) => request.body as { message: string; operation_id: string });
    expect(bodies.map((b) => b.message)).toEqual(["first", "second"]);
    expect(bodies.every((b) => isValidId(b.operation_id))).toBe(true);
    expect(rec.stderr.join("\n")).toContain("messages response missing turn_id");
    // Subscribe-first: the failed turn opened a tail too (before its POST
    // came back without an turn_id) — and the failure closed it.
    expect(rec.streamSignals).toHaveLength(2);
    expect(rec.streamSignals[0]?.aborted).toBe(true);
  });

  test("REPL reports non-CliError turn failures as unexpected errors", async () => {
    const rec = makeRecorder();
    const runRepl: RunRepl = async (options) => {
      await options.onTurnError?.(new Error(REPL_PLAIN_ERROR));
      return REPL_EXIT_OK;
    };
    const effect = steerEffectFromArgs(
      FLEET_ID,
      undefined,
      { forceTty: true },
      { stdin: streamFrom([], false), stdout: nullOutput(), streamGet: completeStream(rec), runRepl },
    ).pipe(Effect.provide(testLayer(rec)));

    const exit = await Effect.runPromiseExit(effect);
    expect(Exit.isSuccess(exit)).toBe(true);
    const renderedErrors = rec.stderr.join("\n");
    expect(renderedErrors).toContain(REPL_PLAIN_ERROR);
    expect(renderedErrors).toContain(REPL_REPORT_SUGGESTION);
    expect(rec.requests).toHaveLength(0);
  });

  test("SIGINT during the fallback poll breaks promptly instead of waiting out the timeout", async () => {
    const rec = makeRecorder();
    const signalSource = new ReplSignalEmitter();
    const noTerminalStream = async (
      _url: string,
      _headers: Record<string, string>,
      _onEvent: StreamGetCallback,
      options?: { signal?: AbortSignal },
    ): Promise<void> => {
      if (options?.signal) rec.streamSignals.push(options.signal);
    };
    let polls = 0;
    const effect = steerEffectFromArgs(
      FLEET_ID,
      undefined,
      { forceTty: true },
      { stdin: streamFrom(["howdy\n"], false), stdout: nullOutput(), streamGet: noTerminalStream, signalSource },
    ).pipe(Effect.provide(testLayer(rec, <T>(input: HttpRequestInput) => {
      if (input.method === POST) return { turn_id: TURN_ID } as T;
      polls += 1;
      signalSource.emit(SIGINT);
      return { items: [] } as T;
    })));

    const exit = await Effect.runPromiseExit(effect);
    expect(Exit.isFailure(exit)).toBe(true);
    expect(polls).toBe(1);
  });
});
