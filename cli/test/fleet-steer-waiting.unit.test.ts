// Tests for fleet steer waiting/sleeping exits, multi-hop auto-approved
// continuations, tool backfill on waiting turns, and structured failure errors.

import { describe, expect, test } from "bun:test";
import { Cause, Effect, Exit, Layer, Option } from "effect";

import { steerEffectFromArgs } from "../src/commands/fleet/steer.ts";
import { KIND_TURN_COMPLETE } from "../src/commands/fleet/steer-turns.ts";
import { TURN_STATUS } from "../src/constants/turn-status.ts";
import { ConfigError, InterruptedError, ServerError } from "../src/errors/index.ts";
import { HttpClient, type HttpRequestInput } from "../src/services/http-client.ts";
import type { StreamGetCallback } from "../src/lib/sse.ts";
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
    const events = [
      { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: TURN_ID, status: TURN_STATUS.WAITING, final_reply: "Should I proceed with staging?" } },
    ] satisfies Parameters<StreamGetCallback>[0][];

    const exit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, "deploy", {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: eventStream(events),
      }).pipe(Effect.provide(makeLayer(rec, httpReply))),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    const out = rec.stdout.join("\n");
    expect(out).toContain(`turn ${TURN_ID} ${TURN_STATUS.WAITING}`);
    expect(out).toContain("Waiting for input");
    expect(out).toContain("ask_user");
  });

  test("sleeping turn exits 0 with valid positional schedule list guidance", async () => {
    const rec = makeRecorder();
    const events = [
      { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: TURN_ID, status: TURN_STATUS.SLEEPING } },
    ] satisfies Parameters<StreamGetCallback>[0][];

    const exit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, "remind me in 5m", {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: eventStream(events),
      }).pipe(Effect.provide(makeLayer(rec))),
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
      steerEffectFromArgs(FLEET_ID, "open pr", {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: eventStream([
          { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: TURN_ID, status: TURN_STATUS.WAITING } },
        ]),
      }).pipe(Effect.provide(makeLayer(rec, httpReply))),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    const out = rec.stdout.join("\n");
    expect(out).toContain("PR #99 opened.");
    expect(out).toContain(`turn ${THIRD_TURN_ID} ${TURN_STATUS.PROCESSED}`);
  });

  test("waiting turn warns on transient continuation lookup error and propagates AuthError", async () => {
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
    const noMatchExit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, "pause", {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: eventStream([
          { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: TURN_ID, status: TURN_STATUS.WAITING } },
        ]),
      }).pipe(Effect.provide(makeLayer(rec, httpReply))),
    );
    expect(Exit.isSuccess(noMatchExit)).toBe(true);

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
    const warnExit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, "pause", {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: eventStream([
          { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: TURN_ID, status: TURN_STATUS.WAITING } },
        ]),
      }).pipe(Effect.provide(Layer.merge(makeLayer(recWarn), failingGetHttp))),
    );
    expect(Exit.isSuccess(warnExit)).toBe(true);
    expect(recWarn.stderr.join("\n")).toContain("Continuation status could not be refreshed");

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
    const authExit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, "pause", {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: eventStream([
          { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: TURN_ID, status: TURN_STATUS.WAITING } },
        ]),
      }).pipe(Effect.provide(Layer.merge(makeLayer(recAuth), authFailHttp))),
    );
    const authErr = errorOf(authExit);
    expect(authErr).toBeInstanceOf(ServerError);
    if (authErr instanceof ServerError) {
      expect(authErr.status).toBe(401);
      expect(authErr.code).toBe("UZ-AUTH-002");
    }
  });

  test("cancelled and fleet_error turns return structured non-ConfigError failures", async () => {
    const cancelRec = makeRecorder();
    const cancelExit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, "stop", {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: eventStream([
          { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: TURN_ID, status: TURN_STATUS.CANCELLED } },
        ]),
      }).pipe(Effect.provide(makeLayer(cancelRec))),
    );
    const cancelErr = errorOf(cancelExit);
    expect(cancelErr).toBeInstanceOf(InterruptedError);
    expect(cancelErr).not.toBeInstanceOf(ConfigError);
    if (cancelErr instanceof InterruptedError) {
      expect(cancelErr.detail).toContain(TURN_ID);
      expect(cancelErr.suggestion).toContain(`agentsfleet fleet turns show ${FLEET_ID} ${TURN_ID}`);
    }

    const errRec = makeRecorder();
    const errExit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, "fail", {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: eventStream([
          { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: TURN_ID, status: TURN_STATUS.FLEET_ERROR } },
        ]),
      }).pipe(Effect.provide(makeLayer(errRec))),
    );
    const fleetErr = errorOf(errExit);
    expect(fleetErr).toBeInstanceOf(ServerError);
    expect(fleetErr).not.toBeInstanceOf(ConfigError);
    if (fleetErr instanceof ServerError) {
      expect(fleetErr.code).toBe("FLEET_TURN_FAILED");
      expect(fleetErr.status).toBe(500);
      expect(fleetErr.detail).toContain(TURN_ID);
      expect(fleetErr.suggestion).toContain(`agentsfleet fleet turns show ${FLEET_ID} ${TURN_ID}`);
    }
  });
});
