// Recovery polling behavior for a submitted fleet event.
import { describe, expect, test } from "bun:test";
import { Effect, Exit, Layer, Redacted } from "effect";
import { steerEffectFromArgs } from "../src/commands/fleet/steer.ts";
import { pollTurnTerminal, STATUS_COMPLETE, STATUS_TIMEOUT } from "../src/commands/fleet/steer-turns.ts";
import { Output } from "../src/services/output.ts";
import { outputDouble } from "./helpers-output-double.ts";
import { ServerError } from "../src/errors/index.ts";
import { TURN_STATUS } from "../src/constants/turn-status.ts";
import { HttpClient, type HttpRequestInput } from "../src/services/http-client.ts";
import { FLEET_ID, TURN_ID, POST, TOKEN, WS_ID, eventStream, streamFrom, nullOutput, makeRecorder, makeLayer } from "./helpers-fleet-steer.ts";

type StreamGetFn = typeof import("../src/lib/sse.ts").streamGet;
const silentStream: StreamGetFn = async (): Promise<void> => {};

describe("reasoning effort on a completed answer", () => {
  const fallback = { requested: "medium", default_level: "high" };
  const notice = "Medium is unavailable. Used model default (High).";
  const terminal = { turn_id: TURN_ID, status: TURN_STATUS.PROCESSED };

  test.each([
    { source: "live and saved", frame: { final_reply: "Answer", effort_fallback: fallback }, saved: fallback },
    { source: "live only", frame: { effort_fallback: fallback }, saved: undefined },
    { source: "saved detail", frame: {}, saved: fallback },
    { source: "poll after disconnect", frame: undefined, saved: fallback },
  ])("prints the $source notice once alongside the answer", async ({ frame, saved }) => {
    const rec = makeRecorder();
    const httpReply = <T>(input: HttpRequestInput): T => (input.method === POST
      ? { turn_id: TURN_ID }
      : { ...terminal, response_text: "Answer", effort_fallback: saved }) as T;
    const streamGet = frame === undefined ? silentStream : eventStream([
      { type: "turn_complete", id: null, data: { ...terminal, ...frame } },
    ]);
    await Effect.runPromise(steerEffectFromArgs(FLEET_ID, "go", {}, {
      stdin: streamFrom([], false), stdout: nullOutput(), streamGet,
    }).pipe(Effect.provide(makeLayer(rec, httpReply))));
    expect(rec.stdout.filter(line => line.includes(notice))).toHaveLength(1);
    expect(rec.stdout.filter(line => line.includes("Answer"))).toHaveLength(1);
    expect(rec.requests.map(request => request.method ?? "GET")).toEqual(["POST", "GET"]);
    expect(rec.stderr).toEqual([]);
  });

  test.each([undefined, null, {}, {requested: "max", default_level: "unknown"}, {requested: "bad\ntext"}])(
    "absent or malformed fallback %j leaves the reply unchanged", async fallbackData => {
      const rec = makeRecorder();
      await Effect.runPromise(steerEffectFromArgs(FLEET_ID, "go", {}, {
        stdin: streamFrom([], false), stdout: nullOutput(),
        streamGet: eventStream([{ type: "turn_complete", id: null,
          data: { ...terminal, final_reply: "Answer", effort_fallback: fallbackData } }]),
      }).pipe(Effect.provide(makeLayer(rec))));
      expect(rec.stdout).toContain("Final reply:\nAnswer");
      expect(rec.stdout.join(" ")).not.toContain("unavailable");
      expect(rec.stderr).toEqual([]);
    });
});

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
        pollIntervalMs: 1,
      }).pipe(Effect.provide(makeLayer(rec, httpReply))),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(pollCount).toBe(2);
  });

  test("keeps the saved turn out of JSON after recovering from a disconnected stream", async () => {
    const rec = makeRecorder();
    const httpReply = <T>(input: HttpRequestInput): T => (input.method === POST
      ? {turn_id: TURN_ID}
      : {turn_id: TURN_ID, status: TURN_STATUS.PROCESSED, response_text: "saved reply", effort_fallback: {requested: "max"}}) as T;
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

