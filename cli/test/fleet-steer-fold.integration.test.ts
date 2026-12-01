// Where the daemon placed a steer: a folded send says it joined the run and
// waits for its own reply on its own event, a queued send says so, and --json
// carries both fields. A daemon that predates the field reads as `started`.

import { describe, expect, test } from "bun:test";
import { Effect, Exit } from "effect";
import { steerEffectFromArgs } from "../src/commands/fleet/steer.ts";
import { KIND_TURN_COMPLETE } from "../src/commands/fleet/steer-turns.ts";
import { TURN_STATUS } from "../src/constants/turn-status.ts";
import { exitToCliError } from "../src/lib/cli-error-render.ts";
import type { StreamGetCallback } from "../src/lib/sse.ts";
import { FLEET_ID, TURN_ID, streamFrom, nullOutput, makeRecorder, makeLayer, eventStream } from "./helpers-fleet-steer.ts";

const RUN_TURN_ID = "0190d5c2-7e1a-7000-8000-00000000e00f";

// The run reports: its own event completes first, then the folded message's,
// answered by the same reply.
const runCompletes = [
  { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: RUN_TURN_ID, status: TURN_STATUS.PROCESSED } },
  { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: TURN_ID, status: TURN_STATUS.PROCESSED } },
] satisfies Parameters<StreamGetCallback>[0][];

const placed = (disposition?: string, folded?: string) => <T>() =>
  ({
    turn_id: TURN_ID,
    ...(disposition === undefined ? {} : { disposition }),
    ...(folded ? { folded_into_turn_id: folded } : {}),
  }) as T;

const ownCompletes = [
  { id: null, type: KIND_TURN_COMPLETE, data: { turn_id: TURN_ID, status: TURN_STATUS.PROCESSED } },
] satisfies Parameters<StreamGetCallback>[0][];

describe("steer — disposition", () => {
  test("a folded send says it joined the run and settles on its own event", async () => {
    const rec = makeRecorder();
    const exit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, "and also this", {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: eventStream(runCompletes),
      }).pipe(Effect.provide(makeLayer(rec, placed("folded", RUN_TURN_ID)))),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(rec.stdout).toContain("added to the current run");
    expect(rec.stdout.some((line) => line.includes(`turn ${TURN_ID}`))).toBe(true);
    expect(rec.stdout.some((line) => line.includes(`turn ${RUN_TURN_ID}`))).toBe(false);
  });

  test("a queued send says it waits behind the current run", async () => {
    const rec = makeRecorder();
    const exit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, "next", {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: eventStream(ownCompletes),
      }).pipe(Effect.provide(makeLayer(rec, placed("queued")))),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(rec.stdout).toContain("queued behind the current run");
  });

  test("--json carries the disposition and the run a fold joined", async () => {
    const rec = makeRecorder();
    const exit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, "and also this", {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: eventStream(runCompletes),
      }).pipe(Effect.provide(makeLayer(rec, placed("folded", RUN_TURN_ID), true))),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    const json = rec.stdout.find((line) => line.startsWith("{"));
    const parsed = JSON.parse(json ?? "{}") as Record<string, unknown>;
    expect(parsed["disposition"]).toBe("folded");
    expect(parsed["folded_into_turn_id"]).toBe(RUN_TURN_ID);
    expect(parsed["turn_id"]).toBe(TURN_ID);
  });

  test("a send the daemon says started carries that in --json", async () => {
    const rec = makeRecorder();
    const exit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, "next", {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: eventStream(ownCompletes),
      }).pipe(Effect.provide(makeLayer(rec, placed("started"), true))),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    const json = rec.stdout.find((line) => line.startsWith("{"));
    const parsed = JSON.parse(json ?? "{}") as Record<string, unknown>;
    expect(parsed["disposition"]).toBe("started");
    expect(parsed).not.toHaveProperty("folded_into_turn_id");
  });

  test.each([["a started send", "started"], ["a daemon that sends no disposition", undefined]])(
    "%s prints no placement line",
    async (_name, disposition) => {
      const rec = makeRecorder();
      const exit = await Effect.runPromiseExit(
        steerEffectFromArgs(FLEET_ID, "next", {}, {
          stdin: streamFrom([], false),
          stdout: nullOutput(),
          streamGet: eventStream(ownCompletes),
        }).pipe(Effect.provide(makeLayer(rec, placed(disposition)))),
      );
      expect(Exit.isSuccess(exit)).toBe(true);
      expect(rec.stdout.join("\n")).not.toContain("current run");
      expect(rec.stdout.join("\n")).not.toContain("queued behind");
    },
  );

  test("a disposition this CLI does not know fails and warns the message may still run", async () => {
    const rec = makeRecorder();
    const exit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, "next", {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: eventStream(ownCompletes),
      }).pipe(Effect.provide(makeLayer(rec, placed("later")))),
    );
    expect(Exit.isFailure(exit)).toBe(true);
    const error = exitToCliError(exit);
    expect(error).toMatchObject({ code: "BAD_RESPONSE", suggestion: expect.stringContaining("may still run") });
  });
});

describe("steer — waiting for a runner", () => {
  test("steer_reports_a_queued_turn_when_no_runner_is_online: the wait for a reply names its turn", async () => {
    const rec = makeRecorder();
    const labels: string[] = [];
    const exit = await Effect.runPromiseExit(
      steerEffectFromArgs(FLEET_ID, "hello", {}, {
        stdin: streamFrom([], false),
        stdout: nullOutput(),
        streamGet: eventStream(ownCompletes),
      }).pipe(Effect.provide(makeLayer(rec, placed("started"), false, {
        progress: (label: string) => Effect.sync(() => { labels.push(label); }),
      }))),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(labels).toEqual([`Waiting for a runner to answer turn ${TURN_ID}`]);
  });
});
