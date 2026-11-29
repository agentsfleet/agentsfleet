// Recovery polling behavior for a submitted fleet event.
import { describe, expect, test } from "bun:test";
import { Effect, Exit, Layer, Redacted } from "effect";
import { steerEffectFromArgs } from "../src/commands/fleet/steer.ts";
import { pollTurnTerminal, STATUS_COMPLETE, STATUS_TIMEOUT } from "../src/commands/fleet/steer-turns.ts";
import { Output } from "../src/services/output.ts";
import { outputDouble } from "./helpers-output-double.ts";
import { ServerError } from "../src/errors/index.ts";
import { TURN_STATUS } from "../src/constants/turn-status.ts";
import { SIGINT } from "../src/constants/signals.ts";
import { HttpClient, type HttpRequestInput } from "../src/services/http-client.ts";
import { ReplSignalEmitter } from "../src/lib/repl.ts";
import { FLEET_ID, TURN_ID, POST, TOKEN, WS_ID, streamFrom, nullOutput, makeRecorder, makeLayer } from "./helpers-fleet-steer.ts";

type StreamGetFn = typeof import("../src/lib/sse.ts").streamGet;
const silentStream: StreamGetFn = async (): Promise<void> => {};

// ── Poll terminal match (lines 213, 216) ──────────────────────────────────

describe("steer — poll terminal match (lines 213, 216)", () => {
  test("poll reuses the matching terminal event after an empty response", async () => {
    const rec = makeRecorder();
    let pollCount = 0;
    const httpReply = <T>(input: HttpRequestInput): T => {
      if (input.method === POST) return { turn_id: TURN_ID } as T;
      pollCount += 1;
      if (pollCount >= 2) {
        return { turn_id: TURN_ID, status: TURN_STATUS.PROCESSED } as T;
      }
      return { items: [] } as T;
    };
    const exit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, "go", {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: silentStream,
      }).pipe(Effect.provide(makeLayer(rec, httpReply))),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(pollCount).toBe(2);
  });

  test("keeps the saved turn out of JSON after recovering from a disconnected stream", async () => {
    const rec = makeRecorder();
    const httpReply = <T>(input: HttpRequestInput): T => (input.method === POST
      ? {turn_id: TURN_ID}
      : {turn_id: TURN_ID, status: TURN_STATUS.PROCESSED, response_text: "saved reply"}) as T;
    const exit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, "go", {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: silentStream,
      }).pipe(Effect.provide(makeLayer(rec, httpReply, true))),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(rec.stdout).toEqual([JSON.stringify({
      turn_id: TURN_ID,
      kind: STATUS_COMPLETE,
      status: TURN_STATUS.PROCESSED,
    })]);
  });

  test("poll aborted signal exits loop immediately (line 216)", async () => {
    const rec = makeRecorder();
    const signalSource = new ReplSignalEmitter();
    let pollCount = 0;
    const httpReply = <T>(input: HttpRequestInput): T => {
      if (input.method === POST) return { turn_id: TURN_ID } as T;
      pollCount += 1;
      signalSource.emit(SIGINT);
      return { items: [] } as T;
    };
    const exit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, undefined, { forceTty: true }, {
        stdin: streamFrom(["hi\n"], false),
        stdout: nullOutput(),
        streamGet: silentStream,
        signalSource,
      }).pipe(Effect.provide(makeLayer(rec, httpReply))),
    );
    expect(Exit.isFailure(exit)).toBe(true);
    expect(pollCount).toBe(1);
  });

  test("poll stops once the caller's signal ends the wait", async () => {
    const ctrl = new AbortController();
    let requestCount = 0;
    const failingHttp = Layer.succeed(HttpClient, {
      request: () =>
        Effect.sync(() => {
          requestCount += 1;
          ctrl.abort();
        }).pipe(
          Effect.flatMap(() =>
            Effect.fail(
              new ServerError({
                detail: "temporary outage",
                suggestion: "retry",
                code: "UZ-INTERNAL-001",
                status: 503,
                transient: true,
                requestId: null,
              }),
            ),
          ),
        ),
    });
    const outcome = await Effect.runPromise(
      pollTurnTerminal(
        WS_ID,
        FLEET_ID,
        TURN_ID,
        Redacted.make(TOKEN),
        ctrl.signal,
      ).pipe(Effect.provide(Layer.merge(failingHttp, Layer.succeed(Output, outputDouble())))),
    );
    expect(outcome.kind).toBe(STATUS_TIMEOUT);
    expect(requestCount).toBe(1);
  });
});

