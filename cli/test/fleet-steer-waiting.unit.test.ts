// Tests for fleet steer waiting/sleeping exits, unbroken live SSE continuation
// handoffs (including early child frame buffering and catching_up gap recovery),
// lossless `continued_by_turn_id` polling recovery, tool backfill, and errors.

import type { StreamGetCallback } from "../src/lib/sse.ts";
import type { HttpRequestInput } from "../src/services/http-client.ts";
import { describe, expect, test } from "bun:test";
import { Cause, Effect, Exit, Layer, Option } from "effect";

import { steerEffectFromArgs } from "../src/commands/fleet/steer.ts";
import { KIND_CHUNK, KIND_TURN_COMPLETE } from "../src/commands/fleet/steer-turns.ts";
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
const FOURTH_TURN_ID = "01910000-0000-7000-8000-000000a6e715";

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

describe("steer — waiting, sleeping, event-driven continuation, and failure errors", () => {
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

  test("live SSE survives opening hello + catching_up(0) handshake, follows continuations, resets reply cleanly, and keeps earliest child", async () => {
    const rec = makeRecorder();
    const events: Parameters<StreamGetCallback>[0][] = [
      { id: "0", type: "hello", data: { kind: "hello", fleet_ids: [FLEET_ID] } },
      { id: "0", type: "catching_up", data: { kind: "catching_up", dropped: 0 } },
      { id: null, type: KIND_CHUNK, data: { turn_id: TURN_ID, fencing_token: "1", text: "Checking access..." } },
      { id: null, type: "turn_received", data: { turn_id: OTHER_TURN_ID, event_type: "continuation", actor: `continuation:${TURN_ID}` } },
      { id: null, type: "turn_received", data: { turn_id: FOURTH_TURN_ID, event_type: "continuation", actor: `continuation:${TURN_ID}` } },
      { id: null, type: "turn_received", data: { turn_id: "unrelated-child", event_type: "continuation", actor: "continuation:unrelated-parent" } },
      { id: null, type: "turn_received", data: { turn_id: "ignored", event_type: "chat", actor: "steer:u" } },
      { id: null, type: "turn_received", data: { turn_id: "ignored", event_type: "continuation", actor: "bad" } },
      { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: TURN_ID, status: TURN_STATUS.WAITING, effort_fallback: {requested: "medium"} } },
      { id: null, type: KIND_CHUNK, data: { turn_id: OTHER_TURN_ID, fencing_token: "2", text: "Checking PR..." } },
      { id: null, type: "turn_received", data: { turn_id: FOURTH_TURN_ID, event_type: "continuation", actor: `continuation:${OTHER_TURN_ID}` } },
      { id: null, type: KIND_CHUNK, data: { turn_id: FOURTH_TURN_ID, fencing_token: "3", text: "superseded child" } },
      { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: OTHER_TURN_ID, status: TURN_STATUS.WAITING, continued_by_turn_id: THIRD_TURN_ID } },
      { id: null, type: KIND_CHUNK, data: { turn_id: THIRD_TURN_ID, fencing_token: "3", text: "PR #99 opened." } },
      { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: THIRD_TURN_ID, status: TURN_STATUS.PROCESSED, final_reply: "PR #99 opened." } },
    ];
    const exit = await Effect.runPromiseExit(
      steerWithEvents("open pr", events).pipe(
        Effect.provide(makeLayer(rec, undefined, false, { write: (s) => Effect.sync(() => { rec.stdout.push(s); }) })),
      ),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    const out = rec.stdout.join("\n");
    expect(out.match(/Medium is unavailable\. Used model default\./g)).toHaveLength(1);
    expect(out).not.toContain("Reply continued");
    expect(out.split("PR #99 opened.").length - 1).toBe(1);
    expect(out).toContain(`turn ${THIRD_TURN_ID} ${TURN_STATUS.PROCESSED}`);
    expect(rec.requests.filter((r) => r.method !== POST && !r.path.includes(`/${THIRD_TURN_ID}`))).toHaveLength(0);
  });

  test("buffers early continuation frames arriving before parent turn_complete and replays them without hanging", async () => {
    const rec = makeRecorder();
    const events: Parameters<StreamGetCallback>[0][] = [
      { id: null, type: "turn_received", data: { turn_id: OTHER_TURN_ID, event_type: "continuation", actor: `continuation:${TURN_ID}` } },
      { id: null, type: KIND_CHUNK, data: { turn_id: OTHER_TURN_ID, fencing_token: "2", text: "Early " } },
      { id: null, type: KIND_CHUNK, data: { turn_id: OTHER_TURN_ID, fencing_token: "2", text: "reply." } },
      { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: OTHER_TURN_ID, status: TURN_STATUS.PROCESSED, final_reply: "Early reply." } },
      { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: TURN_ID, status: TURN_STATUS.WAITING } },
    ];
    const exit = await Effect.runPromiseExit(
      steerWithEvents("open pr", events).pipe(
        Effect.provide(makeLayer(rec, undefined, false, { write: (s) => Effect.sync(() => { rec.stdout.push(s); }) })),
      ),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(rec.stdout.join("")).toContain("Early reply.");
    expect(rec.stdout.join("\n")).toContain(`turn ${OTHER_TURN_ID} ${TURN_STATUS.PROCESSED}`);
  });

  test("mid-stream catching_up(0) and dropped > 0 gap frames exit SSE cleanly and recover via pollTurnTerminal", async () => {
    for (const gapEvents of [
      [{ id: null, type: "catching_up", data: { kind: "catching_up", dropped: 2 } }],
      [
        { id: "0", type: "hello", data: { kind: "hello", fleet_ids: [FLEET_ID] } },
        { id: "0", type: "catching_up", data: { kind: "catching_up", dropped: 0 } },
        { id: null, type: KIND_CHUNK, data: { turn_id: TURN_ID, fencing_token: "1", text: "partial..." } },
        { id: "0", type: "catching_up", data: { kind: "catching_up", dropped: 0 } },
      ],
    ] as Parameters<StreamGetCallback>[0][][]) {
      const rec = makeRecorder();
      const httpReply = <T>(input: HttpRequestInput): T => {
        if (input.method === POST) return { turn_id: TURN_ID } as T;
        if (input.path.includes(`/${TURN_ID}`)) {
          return { turn_id: TURN_ID, status: TURN_STATUS.WAITING, continued_by_turn_id: OTHER_TURN_ID } as T;
        }
        return { turn_id: OTHER_TURN_ID, status: TURN_STATUS.PROCESSED, response_text: "After gap." } as T;
      };
      const exit = await Effect.runPromiseExit(
        steerWithEvents("open pr", gapEvents).pipe(Effect.provide(makeLayer(rec, httpReply))),
      );
      expect(Exit.isSuccess(exit)).toBe(true);
      const out = rec.stdout.join("\n");
      expect(out).toContain("After gap.");
      expect(out).toContain(`turn ${OTHER_TURN_ID} ${TURN_STATUS.PROCESSED}`);
    }
  });

  test("reconciles missed SSE continuation via continued_by_turn_id and chains pollTurnTerminal safely", async () => {
    const rec = makeRecorder();
    const httpReply = <T>(input: HttpRequestInput): T => {
      if (input.method === POST) return { turn_id: TURN_ID } as T;
      if (input.path.includes(`/${TURN_ID}`)) {
        return { turn_id: TURN_ID, status: TURN_STATUS.WAITING, continued_by_turn_id: OTHER_TURN_ID } as T;
      }
      if (input.path.includes(`/${OTHER_TURN_ID}`)) {
        return {
          turn_id: OTHER_TURN_ID,
          status: TURN_STATUS.WAITING,
          continued_by_turn_id: THIRD_TURN_ID,
          effort_fallback: {requested: "max"},
          tool_calls: { calls: [{ call_id: "c-2", name: "request_access", status: "succeeded", duration_ms: 9 }] },
        } as T;
      }
      return { turn_id: THIRD_TURN_ID, status: TURN_STATUS.PROCESSED, response_text: "Recovered reply." } as T;
    };
    const exit = await Effect.runPromiseExit(
      steerWithEvents("open pr", waitingEvent()).pipe(Effect.provide(makeLayer(rec, httpReply))),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    const out = rec.stdout.join("\n");
    expect(out.match(/Max is unavailable\. Used model default\./g)).toHaveLength(1);
    expect(out).toContain("Recovered reply.");
    expect(out).toContain(`turn ${THIRD_TURN_ID} ${TURN_STATUS.PROCESSED}`);
  });

  test("waiting turn with no continued_by_turn_id, wrong turn_id, or non-record reply stays paused cleanly", async () => {
    for (const payload of ["not-an-object", { turn_id: OTHER_TURN_ID, status: TURN_STATUS.WAITING, continued_by_turn_id: THIRD_TURN_ID }]) {
      const rec = makeRecorder();
      const reply = <T>(input: HttpRequestInput): T => (input.method === POST ? { turn_id: TURN_ID } : payload) as T;
      const exit = await Effect.runPromiseExit(
        steerWithEvents("pause", waitingEvent()).pipe(Effect.provide(makeLayer(rec, reply))),
      );
      expect(Exit.isSuccess(exit)).toBe(true);
      expect(rec.stdout.join("\n")).toContain(`turn ${TURN_ID} ${TURN_STATUS.WAITING}`);
    }
  });

  test("cycle guards terminate self-loops and A->B->A cycles across SSE, reconciliation, and polling", async () => {
    const recSse = makeRecorder();
    const sseExit = await Effect.runPromiseExit(
      steerWithEvents("cycle sse", [
        { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: TURN_ID, status: TURN_STATUS.WAITING, continued_by_turn_id: OTHER_TURN_ID } },
        { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: OTHER_TURN_ID, status: TURN_STATUS.WAITING, continued_by_turn_id: TURN_ID } },
      ]).pipe(Effect.provide(makeLayer(recSse, <T>(i: HttpRequestInput) =>
        (i.method === POST ? { turn_id: TURN_ID } : { turn_id: OTHER_TURN_ID, status: TURN_STATUS.WAITING, continued_by_turn_id: OTHER_TURN_ID }) as T))),
    );
    expect(Exit.isSuccess(sseExit)).toBe(true);
    expect(recSse.stdout.join("\n")).toContain(`turn ${OTHER_TURN_ID} ${TURN_STATUS.WAITING}`);

    const recPoll = makeRecorder();
    const pollReply = <T>(input: HttpRequestInput): T => {
      if (input.method === POST) return { turn_id: TURN_ID } as T;
      if (input.path.includes(`/${TURN_ID}`)) return { turn_id: TURN_ID, status: TURN_STATUS.WAITING, continued_by_turn_id: OTHER_TURN_ID } as T;
      return { turn_id: OTHER_TURN_ID, status: TURN_STATUS.WAITING, continued_by_turn_id: OTHER_TURN_ID } as T;
    };
    const pollExit = await Effect.runPromiseExit(
      steerWithEvents("cycle poll", [
        { id: null, type: "catching_up", data: { kind: "catching_up", dropped: 1 } },
      ]).pipe(Effect.provide(makeLayer(recPoll, pollReply))),
    );
    expect(Exit.isSuccess(pollExit)).toBe(true);
    expect(recPoll.stdout.join("\n")).toContain(`turn ${OTHER_TURN_ID} ${TURN_STATUS.WAITING}`);
  });

  test("waiting turn warns on transient reconciliation error and propagates HTTP 401", async () => {
    const recWarn = makeRecorder();
    const warnHttp = Layer.succeed(HttpClient, {
      request: <T>(input: HttpRequestInput) =>
        input.method === POST
          ? Effect.succeed({ turn_id: TURN_ID } as T)
          : Effect.fail(new ServerError({ detail: "blip", suggestion: "retry", code: "UZ-INTERNAL", status: 503, requestId: null })),
    });
    const warnExit = await Effect.runPromiseExit(
      steerWithEvents("pause", waitingEvent()).pipe(Effect.provide(Layer.merge(makeLayer(recWarn), warnHttp))),
    );
    expect(Exit.isSuccess(warnExit)).toBe(true);
    expect(recWarn.stderr.join("\n")).toContain("Continuation status could not be refreshed");

    const authHttp = Layer.succeed(HttpClient, {
      request: <T>(input: HttpRequestInput) =>
        input.method === POST
          ? Effect.succeed({ turn_id: TURN_ID } as T)
          : Effect.fail(new ServerError({ detail: "expired", suggestion: "login", code: "UZ-AUTH-002", status: 401, requestId: null })),
    });
    const authErr = errorOf(
      await Effect.runPromiseExit(
        steerWithEvents("pause", waitingEvent()).pipe(Effect.provide(Layer.merge(makeLayer(makeRecorder()), authHttp))),
      ),
    );
    expect(authErr).toBeInstanceOf(ServerError);
    if (authErr instanceof ServerError) {
      expect(authErr.status).toBe(401);
      expect(authErr.code).toBe("UZ-AUTH-002");
    }
  });

  test("cancelled, fleet_error, and prototype-key wire statuses return structured errors", async () => {
    const cancelErr = errorOf(
      await Effect.runPromiseExit(
        steerWithEvents("stop", [
          { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: TURN_ID, status: TURN_STATUS.CANCELLED } },
        ]).pipe(Effect.provide(makeLayer(makeRecorder()))),
      ),
    );
    expect(cancelErr).toBeInstanceOf(InterruptedError);
    expect(cancelErr).not.toBeInstanceOf(ConfigError);

    for (const status of [TURN_STATUS.FLEET_ERROR, "constructor", "toString"]) {
      const failErr = errorOf(
        await Effect.runPromiseExit(
          steerWithEvents("boom", [
            { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: TURN_ID, status } },
          ]).pipe(Effect.provide(makeLayer(makeRecorder(), <T>(input: HttpRequestInput) =>
            (input.method === POST ? {turn_id: TURN_ID} : {turn_id: TURN_ID, status: TURN_STATUS.FLEET_ERROR}) as T))),
        ),
      );
      expect(failErr).toBeInstanceOf(ServerError);
      if (failErr instanceof ServerError) {
        expect(failErr.code).toBe("FLEET_TURN_FAILED");
        expect(failErr.suggestion).toContain(`agentsfleet fleet turns show ${FLEET_ID} ${TURN_ID}`);
      }
    }
  });
});
