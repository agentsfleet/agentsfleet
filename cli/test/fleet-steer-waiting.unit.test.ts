// Tests for fleet steer waiting/sleeping exits, multi-hop auto-approved
// continuations, tool backfill on waiting turns, and structured failure errors.

import type { StreamGetCallback } from "../src/lib/sse.ts";
import type { HttpRequestInput } from "../src/services/http-client.ts";
import { describe, expect, test } from "bun:test";
import { Cause, Effect, Exit, Layer, Option } from "effect";

import { steerEffectFromArgs } from "../src/commands/fleet/steer.ts";
import { KIND_TURN_COMPLETE } from "../src/commands/fleet/steer-turns.ts";
import { TURN_STATUS } from "../src/constants/turn-status.ts";
import { ConfigError, InterruptedError, ServerError } from "../src/errors/index.ts";
import { HttpClient } from "../src/services/http-client.ts";
import {
  FLEET_ID,
  OTHER_TURN_ID,
  POST,
  TURN_ID,
  eventStream,
  makeLayer,
  makeRecorder,
  nullOutput,
  streamFrom,
} from "./helpers-fleet-steer.ts";

const THIRD_TURN_ID = "01910000-0000-7000-8000-000000a6e714";

const errorOf = <A, E>(exit: Exit.Exit<A, E>): E | null =>
  Exit.isFailure(exit) ? Option.getOrNull(Cause.findErrorOption(exit.cause)) : null;

const waitingEvent = (finalReply?: string) =>
  [
    {
      id: null,
      type: KIND_TURN_COMPLETE,
      data: finalReply === undefined
        ? { turn_id: TURN_ID, status: TURN_STATUS.WAITING }
        : { turn_id: TURN_ID, status: TURN_STATUS.WAITING, final_reply: finalReply },
    },
  ] satisfies Parameters<StreamGetCallback>[0][];

const steerWithEvents = (
  prompt: string,
  events: Parameters<StreamGetCallback>[0][],
) =>
  steerEffectFromArgs(FLEET_ID, prompt, {}, {
    stdin: streamFrom([], false),
    stdout: nullOutput(),
    streamGet: eventStream(events),
  });

describe("steer — waiting, sleeping, continuation, and failure errors", () => {
  test("waiting turn with a human question replays missed tool calls and exits 0", async () => {
    const rec = makeRecorder();
    const httpReply = <T>(input: HttpRequestInput): T => {
      if (input.method === POST) return { turn_id: TURN_ID } as T;
      return {
        turn_id: TURN_ID,
        status: TURN_STATUS.WAITING,
        response_text: "Should I proceed with staging?",
        tool_calls: { calls: [{ call_id: "c-wait", name: "ask_user", status: "succeeded", duration_ms: 12 }] },
      } as T;
    };
    const exit = await Effect.runPromiseExit(
      steerWithEvents("deploy", waitingEvent("Should I proceed with staging?")).pipe(
        Effect.provide(makeLayer(rec, httpReply)),
      ),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    const out = rec.stdout.join("\n");
    expect(out).toContain(`turn ${TURN_ID} ${TURN_STATUS.WAITING}`);
    expect(out).toContain("Waiting for input");
    expect(out).toContain("ask_user");
  });

  test("sleeping turn exits 0 with valid positional schedule list guidance", async () => {
    const rec = makeRecorder();
    const exit = await Effect.runPromiseExit(
      steerWithEvents("remind me in 5m", [
        { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: TURN_ID, status: TURN_STATUS.SLEEPING } },
      ]).pipe(Effect.provide(makeLayer(rec))),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    const out = rec.stdout.join("\n");
    expect(out).toContain(`Sleeping on a timer — inspect: agentsfleet fleet schedule list ${FLEET_ID}`);
    expect(out).not.toContain("schedule list --fleet");
  });

  test("waiting turn with empty reply follows chained multi-hop auto-continuations to processed reply", async () => {
    const rec = makeRecorder();
    const httpReply = <T>(input: HttpRequestInput): T => {
      if (input.method === POST) return { turn_id: TURN_ID } as T;
      if (input.path.includes(`/${TURN_ID}`)) {
        return { turn_id: TURN_ID, status: TURN_STATUS.WAITING, response_text: "" } as T;
      }
      if (input.path.includes(`/${OTHER_TURN_ID}`)) {
        return { turn_id: OTHER_TURN_ID, status: TURN_STATUS.WAITING, response_text: "" } as T;
      }
      if (input.path.includes(`/${THIRD_TURN_ID}`)) {
        return { turn_id: THIRD_TURN_ID, status: TURN_STATUS.PROCESSED, response_text: "PR #99 opened." } as T;
      }
      return {
        items: [
          { turn_id: THIRD_TURN_ID, resumes_turn_id: OTHER_TURN_ID, status: TURN_STATUS.PROCESSED },
          { turn_id: OTHER_TURN_ID, resumes_turn_id: TURN_ID, status: TURN_STATUS.WAITING },
        ],
      } as T;
    };
    const exit = await Effect.runPromiseExit(
      steerWithEvents("open pr", waitingEvent()).pipe(Effect.provide(makeLayer(rec, httpReply))),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    const out = rec.stdout.join("\n");
    expect(out).toContain("PR #99 opened.");
    expect(out).toContain(`turn ${THIRD_TURN_ID} ${TURN_STATUS.PROCESSED}`);
  });

  test("waiting turn without matching continuation stays paused cleanly", async () => {
    const rec = makeRecorder();
    const httpReply = <T>(input: HttpRequestInput): T => {
      if (input.method === POST) return { turn_id: TURN_ID } as T;
      if (input.path.includes(`/${TURN_ID}`)) {
        return { turn_id: TURN_ID, status: TURN_STATUS.WAITING, response_text: "" } as T;
      }
      return {
        items: ["skip-non-record", { turn_id: OTHER_TURN_ID, resumes_turn_id: "different-turn" }],
      } as T;
    };
    const exit = await Effect.runPromiseExit(
      steerWithEvents("pause", waitingEvent()).pipe(Effect.provide(makeLayer(rec, httpReply))),
    );
    expect(Exit.isSuccess(exit)).toBe(true);

    const badSchemaRec = makeRecorder();
    const badSchemaReply = <T>(input: HttpRequestInput): T =>
      (input.method === POST ? { turn_id: TURN_ID } : "not-an-object") as T;
    const badSchemaExit = await Effect.runPromiseExit(
      steerWithEvents("pause", waitingEvent()).pipe(Effect.provide(makeLayer(badSchemaRec, badSchemaReply))),
    );
    expect(Exit.isSuccess(badSchemaExit)).toBe(true);
  });

  test("waiting turn warns on transient continuation lookup error", async () => {
    const recWarn = makeRecorder();
    const failingGetHttp = Layer.succeed(HttpClient, {
      request: <T>(input: HttpRequestInput) => {
        recWarn.requests.push(input);
        if (input.method === POST) return Effect.succeed({ turn_id: TURN_ID } as T);
        return Effect.fail(new ServerError({
          detail: "transient lookup error",
          suggestion: "retry",
          code: "UZ-INTERNAL",
          status: 503,
          requestId: null,
        }));
      },
    });
    const exit = await Effect.runPromiseExit(
      steerWithEvents("pause", waitingEvent()).pipe(
        Effect.provide(Layer.merge(makeLayer(recWarn), failingGetHttp)),
      ),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(recWarn.stderr.join("\n")).toContain("Continuation status could not be refreshed");
  });

  test("waiting turn propagates HTTP 401 auth errors during continuation lookup", async () => {
    const recAuth = makeRecorder();
    const authFailHttp = Layer.succeed(HttpClient, {
      request: <T>(input: HttpRequestInput) => {
        if (input.method === POST) return Effect.succeed({ turn_id: TURN_ID } as T);
        return Effect.fail(new ServerError({
          detail: "expired",
          suggestion: "login again",
          code: "UZ-AUTH-002",
          status: 401,
          requestId: null,
        }));
      },
    });
    const exit = await Effect.runPromiseExit(
      steerWithEvents("pause", waitingEvent()).pipe(
        Effect.provide(Layer.merge(makeLayer(recAuth), authFailHttp)),
      ),
    );
    const authErr = errorOf(exit);
    expect(authErr).toBeInstanceOf(ServerError);
    if (authErr instanceof ServerError) {
      expect(authErr.status).toBe(401);
      expect(authErr.code).toBe("UZ-AUTH-002");
    }
  });

  test("cancelled, fleet_error, and prototype-key wire statuses return structured errors", async () => {
    const cancelExit = await Effect.runPromiseExit(
      steerWithEvents("stop", [
        { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: TURN_ID, status: TURN_STATUS.CANCELLED } },
      ]).pipe(Effect.provide(makeLayer(makeRecorder()))),
    );
    const cancelErr = errorOf(cancelExit);
    expect(cancelErr).toBeInstanceOf(InterruptedError);
    expect(cancelErr).not.toBeInstanceOf(ConfigError);

    for (const status of [TURN_STATUS.FLEET_ERROR, "constructor", "toString"]) {
      const failExit = await Effect.runPromiseExit(
        steerWithEvents("boom", [
          { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: TURN_ID, status } },
        ]).pipe(Effect.provide(makeLayer(makeRecorder()))),
      );
      const failErr = errorOf(failExit);
      expect(failErr).toBeInstanceOf(ServerError);
      if (failErr instanceof ServerError) {
        expect(failErr.code).toBe("FLEET_TURN_FAILED");
        expect(failErr.suggestion).toContain(`agentsfleet fleet turns show ${FLEET_ID} ${TURN_ID}`);
      }
    }
  });
});
