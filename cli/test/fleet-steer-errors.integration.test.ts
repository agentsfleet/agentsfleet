// Stream error handling and REPL failures for fleet steer.
import { describe, expect, test } from "bun:test";
import { Effect, Exit, Redacted } from "effect";

import { steerEffectFromArgs } from "../src/commands/fleet/steer.ts";
import {
  KIND_TURN_COMPLETE,
  STATUS_SSE_DISCONNECTED,
  openTurnTail,
} from "../src/commands/fleet/steer-turns.ts";
import { TURN_STATUS } from "../src/constants/turn-status.ts";
import { type HttpRequestInput } from "../src/services/http-client.ts";
// Shared fixtures + mocked-layer config — single source of truth with the
// part-1 steer suite so the two files cannot drift apart (makeLayer closes
// over the part-1 constants, so only the values used directly here are imported).
import {
  CALL_POST,
  CALL_STREAM_OPEN,
  FLEET_ID,
  TURN_ID,
  OTHER_TURN_ID,
  POST,
  TOKEN,
  streamFrom,
  nullOutput,
  makeRecorder,
  makeLayer,
} from "./helpers-fleet-steer.ts";

type StreamGetFn = typeof import("../src/lib/sse.ts").streamGet;

// ── SSE error path (lines 139-141) ────────────────────────────────────────

describe("steer — SSE error path (lines 139-141)", () => {
  test("stream frames for a different turn_id are ignored", async () => {
    const rec = makeRecorder();
    const otherTurnStream: StreamGetFn = async (_url, _headers, cb) => {
      cb({
        id: null,
        type: KIND_TURN_COMPLETE,
        data: {
          turn_id: OTHER_TURN_ID,
          status: TURN_STATUS.PROCESSED,
        },
      });
    };
    const handle = await Effect.runPromise(
      openTurnTail(
        "ws_test",
        FLEET_ID,
        Redacted.make(TOKEN),
        otherTurnStream,
      ).pipe(Effect.provide(makeLayer(rec))),
    );
    handle.deliverTurnId(TURN_ID);
    const outcome = await handle.awaitOutcome();
    expect(outcome.kind).toBe(STATUS_SSE_DISCONNECTED);
    expect(rec.stdout).toEqual([]);
  });
});

// ── Subscribe-first failure paths degrade to today's behaviour ────────────

describe("steer — subscribe-first failure paths", () => {
  test("test_stream_open_failure_degrades_to_poll", async () => {
    const rec = makeRecorder();
    const calls: string[] = [];
    const failingStream: StreamGetFn = async (): Promise<void> => {
      calls.push(CALL_STREAM_OPEN);
      throw new Error("connection refused");
    };
    const httpReply = <T>(input: HttpRequestInput): T => {
      if (input.method === POST) {
        calls.push(CALL_POST);
        return { turn_id: TURN_ID } as T;
      }
      return { turn_id: TURN_ID, status: TURN_STATUS.PROCESSED } as T;
    };
    const exit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, "go", {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: failingStream,
      }).pipe(Effect.provide(makeLayer(rec, httpReply))),
    );
    // The broken stream never blocks the send: the POST still fires, the
    // terminal poll recovers, and the outcome renders exactly as today.
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(calls).toEqual([CALL_STREAM_OPEN, CALL_POST]);
    expect(rec.requests.some((r) => r.method !== POST)).toBe(true);
    expect(rec.stdout.join("\n")).toContain(`${TURN_ID} ${TURN_STATUS.PROCESSED}`);
  });

  test("test_post_failure_closes_stream", async () => {
    const rec = makeRecorder();
    let closeCount = 0;
    const trackedStream: StreamGetFn = (_url, _headers, _cb, options) =>
      new Promise<void>((resolveStream) => {
        options?.onOpen?.();
        options?.signal?.addEventListener(
          "abort",
          () => {
            closeCount += 1;
            resolveStream();
          },
          { once: true },
        );
      });
    const httpReply = <T>(input: HttpRequestInput): T => {
      if (input.method === POST) throw new Error("post exploded");
      return { items: [] } as T;
    };
    const exit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, "go", {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: trackedStream,
      }).pipe(Effect.provide(makeLayer(rec, httpReply))),
    );
    // The failed send aborts the tail exactly once — no orphan connection —
    // and nothing was rendered from a turn that never produced an event.
    expect(Exit.isFailure(exit)).toBe(true);
    expect(closeCount).toBe(1);
    expect(rec.stdout).toEqual([]);
  });
});
