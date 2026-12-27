// Unit coverage for the steer event tail (openTurnTail): the pre-id buffer
// (replay order, foreign/id-less drop), the post-promote live path, tail
// lifecycle on success / late error / abort, and the subscription-ready gate.

import { describe, expect, test } from "bun:test";
import { Effect, Exit, Redacted } from "effect";
import { PassThrough } from "node:stream";

import { steerEffectFromArgs } from "../src/commands/fleet/steer.ts";
import {
  KIND_CHUNK,
  KIND_TURN_COMPLETE,
  STATUS_COMPLETE,
  STATUS_SSE_DISCONNECTED,
  openTurnTail,
  pollTurnTerminal,
} from "../src/commands/fleet/steer-turns.ts";
import { TURN_STATUS } from "../src/constants/turn-status.ts";
import type { HttpRequestInput } from "../src/services/http-client.ts";
import { makeStdioOutput, OUTPUT_FORMAT } from "../src/services/output.ts";
import {
  TURN_ID,
  FLEET_ID,
  OTHER_TURN_ID,
  POST,
  SINGLE_MESSAGE,
  TOKEN,
  WS_ID,
  eventStream,
  makeLayer,
  makeRecorder,
  nullOutput,
  postedTurn,
  streamFrom,
} from "./helpers-fleet-steer.ts";

// ── Pre-id buffer: replay order, foreign drop, bounds ─────────────────────

type SteerFrame = Parameters<typeof eventStream>[0][number];

const chunkFrame = (turnId: string, text: string): SteerFrame =>
  ({ id: null, type: KIND_CHUNK, data: { turn_id: turnId, text, fencing_token: "1" } });
const completeFrame = (turnId: string): SteerFrame =>
  ({ id: null, type: KIND_TURN_COMPLETE, data: { turn_id: turnId, status: TURN_STATUS.PROCESSED } });

test("the terminal joins reply fragments and prints a corrected final answer after interleaved activity", async () => {
  const stdout = new PassThrough();
  const output = makeStdioOutput({stdout, stderr: new PassThrough(), format: OUTPUT_FORMAT.text});
  const chunks: string[] = [];
  stdout.on("data", chunk => chunks.push(String(chunk)));
  const handle = await Effect.runPromise(openTurnTail(WS_ID, FLEET_ID, Redacted.make(TOKEN), eventStream([
    chunkFrame(TURN_ID, "Sub"), chunkFrame(TURN_ID, "total"),
    {id: null, type: "tool_call_started", data: {turn_id: TURN_ID, fencing_token: "1", name: "file_read"}},
    chunkFrame(TURN_ID, ": 50"),
    {id: null, type: KIND_TURN_COMPLETE, data: {turn_id: TURN_ID, status: TURN_STATUS.PROCESSED, final_reply: "Subtotal: 60"}},
  ])).pipe(Effect.provide(makeLayer(makeRecorder(), undefined, false, output))));
  handle.deliverTurnId(TURN_ID);
  await handle.awaitOutcome();
  await handle.close();
  expect(chunks.join("")).toBe("Final reply:\nSubtotal\n[tool] file_read starting\nReply continued\n: 50\nFinal reply:\nSubtotal: 60\n");
});

describe("steer — pre-id frames buffer until the POST names the event", () => {
  test("test_pre_id_frames_replayed_in_order", async () => {
    const rec = makeRecorder();
    const exit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, SINGLE_MESSAGE, {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: eventStream([
          chunkFrame(TURN_ID, "first words"),
          chunkFrame(TURN_ID, "second words"),
          completeFrame(TURN_ID),
        ]),
      }).pipe(Effect.provide(makeLayer(rec))),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    const first = rec.stdout.findIndex((l) => l.includes("first words"));
    const second = rec.stdout.findIndex((l) => l.includes("second words"));
    expect(first).toBeGreaterThanOrEqual(0);
    expect(second).toBeGreaterThan(first);
    // No overflow → no truncation notice.
    expect(rec.stdout.some((l) => l.includes("dropped live"))).toBe(false);
  });

  test("test_foreign_event_frames_dropped", async () => {
    const rec = makeRecorder();
    const exit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, SINGLE_MESSAGE, {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: eventStream([
          chunkFrame(OTHER_TURN_ID, "foreign words"),
          // An id-less frame's ownership is unknown — dropped, never rendered.
          { id: null, type: KIND_CHUNK, data: { text: "ghost words" } },
          chunkFrame(TURN_ID, "our words"),
          completeFrame(TURN_ID),
        ]),
      }).pipe(Effect.provide(makeLayer(rec))),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(rec.stdout.some((l) => l.includes("foreign words"))).toBe(false);
    expect(rec.stdout.some((l) => l.includes("ghost words"))).toBe(false);
    expect(rec.stdout.some((l) => l.includes("our words"))).toBe(true);
  });

});

// ── Post-promote live path: frames after the id bypass the buffer ─────────

describe("steer — frames after the event is named render live", () => {
  test("a buffered gap cannot be overwritten by an in-flight completion after abort", async () => {
    const rec = makeRecorder();
    let pump: ((frame: SteerFrame) => boolean | void) | undefined;
    const handle = await Effect.runPromise(openTurnTail(WS_ID, FLEET_ID, Redacted.make(TOKEN), async (_, __, cb, options) => {
      pump = cb;
      cb({id: null, type: "catching_up", data: {dropped: 1}});
      await new Promise<void>(resolve => options?.signal?.addEventListener("abort", () => resolve(), {once: true}));
    }).pipe(Effect.provide(makeLayer(rec))));
    handle.deliverTurnId(TURN_ID);
    expect(pump?.(chunkFrame(TURN_ID, "stale"))).toBe(false);
    expect(pump?.(completeFrame(TURN_ID))).toBe(false);
    expect((await handle.awaitOutcome()).kind).toBe("sse_disconnected");
    expect(rec.stdout).toEqual([]);
    await handle.close();
  });

  test("post-promote frames render immediately and turn_complete stops the stream", async () => {
    const rec = makeRecorder();
    let pump: ((frame: SteerFrame) => boolean | void) | undefined;
    let holdOpen: () => void = () => {};
    const manualStream: typeof import("../src/lib/sse.ts").streamGet = (_url, _headers, cb) =>
      new Promise<void>((resolveStream) => {
        pump = cb;
        holdOpen = resolveStream;
      });
    const handle = await Effect.runPromise(
      openTurnTail(WS_ID, FLEET_ID, Redacted.make(TOKEN), manualStream).pipe(
        Effect.provide(makeLayer(rec)),
      ),
    );
    handle.deliverTurnId(TURN_ID);
    pump?.(chunkFrame(TURN_ID, "live words"));
    // Rendered synchronously through the promoted filter — never buffered.
    expect(rec.stdout.some((l) => l.includes("live words"))).toBe(true);
    // An id-less turn_complete must not terminate the tail — its ownership
    // is unknown, so it is dropped (undefined), not forwarded as false.
    expect(pump?.({ id: null, type: KIND_TURN_COMPLETE, data: { status: TURN_STATUS.PROCESSED } })).toBeUndefined();
    // The stream-stopping false must be forwarded through the live path;
    // dropping it would leave the tail waiting for more frames.
    expect(pump?.(completeFrame(TURN_ID))).toBe(false);
    holdOpen();
    const outcome = await handle.awaitOutcome();
    expect(outcome.kind).toBe(STATUS_COMPLETE);
  });

  test("a pre-id frame replays before post-promote frames render live", async () => {
    const rec = makeRecorder();
    let pump: ((frame: SteerFrame) => boolean | void) | undefined;
    let holdOpen: () => void = () => {};
    const manualStream: typeof import("../src/lib/sse.ts").streamGet = (_url, _headers, cb) =>
      new Promise<void>((resolveStream) => {
        pump = cb;
        holdOpen = resolveStream;
      });
    const handle = await Effect.runPromise(
      openTurnTail(WS_ID, FLEET_ID, Redacted.make(TOKEN), manualStream).pipe(
        Effect.provide(makeLayer(rec)),
      ),
    );
    pump?.(chunkFrame(TURN_ID, "first words"));
    expect(rec.stdout).toEqual([]);
    handle.deliverTurnId(TURN_ID);
    pump?.(chunkFrame(TURN_ID, "second words"));
    const first = rec.stdout.findIndex((l) => l.includes("first words"));
    const second = rec.stdout.findIndex((l) => l.includes("second words"));
    expect(first).toBeGreaterThanOrEqual(0);
    expect(second).toBeGreaterThan(first);
    holdOpen();
    handle.close();
    const outcome = await handle.awaitOutcome();
    expect(outcome.kind).toBe(STATUS_SSE_DISCONNECTED);
  });
});

// ── Success path releases the tail; buffered answers beat late errors ─────

describe("steer — tail lifecycle on success and late stream error", () => {
  test("after a successful steer the acquire/release scope aborts the tail", async () => {
    const rec = makeRecorder();
    const streamSignals: AbortSignal[] = [];
    // Silent stream: no frames, clean end — only the release scope can abort
    // this signal, so the assertion isolates close-on-success.
    const silentCapturing: typeof import("../src/lib/sse.ts").streamGet = (_url, _headers, _cb, options) => {
      if (options?.signal) streamSignals.push(options.signal);
      options?.onOpen?.();
      return Promise.resolve();
    };
    const httpReply = <T>(input: HttpRequestInput): T => {
      if (input.method === POST) return postedTurn<T>();
      return { turn_id: TURN_ID, status: TURN_STATUS.PROCESSED } as T;
    };
    const exit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, SINGLE_MESSAGE, {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: silentCapturing,
      }).pipe(Effect.provide(makeLayer(rec, httpReply))),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(streamSignals).toHaveLength(1);
    expect(streamSignals[0]?.aborted).toBe(true);
  });

  test("a buffered turn_complete wins over a late stream error — no redundant poll", async () => {
    const rec = makeRecorder();
    let pump: ((frame: SteerFrame) => boolean | void) | undefined;
    let failStream: (err: Error) => void = () => {};
    const failingAfterFrames: typeof import("../src/lib/sse.ts").streamGet = (_url, _headers, cb) =>
      new Promise<void>((_resolve, reject) => {
        pump = cb;
        failStream = reject;
      });
    const handle = await Effect.runPromise(
      openTurnTail(WS_ID, FLEET_ID, Redacted.make(TOKEN), failingAfterFrames).pipe(
        Effect.provide(makeLayer(rec)),
      ),
    );
    pump?.(completeFrame(TURN_ID));
    failStream(new Error("stream torn down"));
    handle.deliverTurnId(TURN_ID);
    const outcome = await handle.awaitOutcome();
    expect(outcome.kind).toBe(STATUS_COMPLETE);
  });
});

// ── Ready-timeout: a tail that never opens is closed unheard ──────────────

describe("steer — a tail that never becomes ready is closed and the poll decides", () => {
  test("ready-timeout closes the tail and resolves the turn from the durable poll", async () => {
    const rec = makeRecorder();
    const streamSignals: AbortSignal[] = [];
    // Never calls onOpen and never settles until aborted: the only way this
    // turn can succeed (before the test timeout) is the timed-out branch —
    // the live path would wait forever on a stream that never ends.
    const neverReady: typeof import("../src/lib/sse.ts").streamGet = (_url, _headers, _cb, options) =>
      new Promise<void>((resolveStream) => {
        if (options?.signal) streamSignals.push(options.signal);
        options?.signal?.addEventListener("abort", () => resolveStream(), { once: true });
      });
    const httpReply = <T>(input: HttpRequestInput): T => {
      if (input.method === POST) return postedTurn<T>();
      return { turn_id: TURN_ID, status: TURN_STATUS.PROCESSED } as T;
    };
    const exit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, SINGLE_MESSAGE, {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: neverReady,
        tailOpenMaxWaitMs: 25,
      }).pipe(Effect.provide(makeLayer(rec, httpReply))),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(rec.requests.some((r) => r.method !== POST)).toBe(true);
    expect(rec.stdout.join("\n")).toContain(`${TURN_ID} ${TURN_STATUS.PROCESSED}`);
    expect(streamSignals[0]?.aborted).toBe(true);
  });
});

// ── Already-aborted signal at tail open ───────────────────────────────────

describe("steer — tail opened with an already-aborted signal", () => {
  test("should deliver the aborted signal to the stream and render nothing", async () => {
    const rec = makeRecorder();
    const ctrl = new AbortController();
    ctrl.abort();
    let sawAbortedSignal = false;
    const signalProbe: typeof import("../src/lib/sse.ts").streamGet = async (
      _url,
      _headers,
      _cb,
      options,
    ): Promise<void> => {
      sawAbortedSignal = options?.signal?.aborted === true;
    };
    const handle = await Effect.runPromise(
      openTurnTail(WS_ID, FLEET_ID, Redacted.make(TOKEN), signalProbe, ctrl.signal).pipe(
        Effect.provide(makeLayer(rec)),
      ),
    );
    const outcome = await handle.awaitOutcome();
    expect(sawAbortedSignal).toBe(true);
    expect(outcome.kind).toBe(STATUS_SSE_DISCONNECTED);
    expect(rec.stdout).toEqual([]);
  });
});

test("a parent abort after tail open stops the stream without rendering a reply", async () => {
  const rec = makeRecorder();
  const parent = new AbortController();
  let streamSignal: AbortSignal | undefined;
  const pendingStream: typeof import("../src/lib/sse.ts").streamGet = (_url, _headers, _cb, options) =>
    new Promise<void>((resolve) => {
      streamSignal = options?.signal;
      options?.onOpen?.();
      options?.signal?.addEventListener("abort", () => resolve(), { once: true });
    });
  const handle = await Effect.runPromise(
    openTurnTail(WS_ID, FLEET_ID, Redacted.make(TOKEN), pendingStream, parent.signal).pipe(
      Effect.provide(makeLayer(rec)),
    ),
  );
  expect(await handle.awaitReady()).toBe("tail_opened");
  parent.abort();
  expect(streamSignal?.aborted).toBe(true);
  expect((await handle.awaitOutcome()).kind).toBe(STATUS_SSE_DISCONNECTED);
  expect(rec.stdout).toEqual([]);
});

test("invalid, sub-millisecond, and overflowing timer overrides fall back to safe defaults", async () => {
  const queuedReply = <T>(): T => ({ turn_id: TURN_ID, status: TURN_STATUS.QUEUED }) as T;
  for (const bad of [0, 0.5, -1, Number.NaN, Number.POSITIVE_INFINITY, 2_147_483_648]) {
    const rec = makeRecorder();
    const pending: typeof import("../src/lib/sse.ts").streamGet = (_u, _h, _c, opts) =>
      new Promise<void>((resolve) => {
        const openTimer = setTimeout(() => opts?.onOpen?.(), 15);
        opts?.signal?.addEventListener("abort", () => { clearTimeout(openTimer); resolve(); }, { once: true });
      });
    const handle = await Effect.runPromise(
      openTurnTail(WS_ID, FLEET_ID, Redacted.make(TOKEN), pending, undefined, bad).pipe(
        Effect.provide(makeLayer(rec)),
      ),
    );
    try {
      expect(await handle.awaitReady()).toBe("tail_opened");
    } finally {
      await handle.close();
    }

    const pollRec = makeRecorder();
    const outcome = await Effect.runPromise(
      pollTurnTerminal(WS_ID, FLEET_ID, TURN_ID, Redacted.make(TOKEN), AbortSignal.timeout(35), undefined, bad).pipe(
        Effect.provide(makeLayer(pollRec, queuedReply)),
      ),
    );
    expect(outcome.kind).toBe("timeout");
    expect(pollRec.requests).toHaveLength(1);
  }
});
