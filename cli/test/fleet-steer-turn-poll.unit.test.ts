import { LifecycleActivityPrinter } from "../src/commands/fleet/lifecycle-activity.ts";
import { ActivityPrinter } from "../src/commands/fleet/task-activity.ts";
import { ToolActivityPrinter } from "../src/commands/fleet/tool-activity.ts";
import { Output } from "../src/services/output.ts";
import { outputDouble } from "./helpers-output-double.ts";
import { describe, expect, test } from "bun:test";
import { Effect, Layer, Redacted } from "effect";
import { TURN_STATUS } from "../src/constants/turn-status.ts";
import {
  FALLBACK_POLL_BACKOFF_CAP_MS,
  FALLBACK_POLL_MS,
  pollTurnTerminal,
  STATUS_COMPLETE,
  STATUS_TIMEOUT,
} from "../src/commands/fleet/steer-turns.ts";
import { HttpClient, type HttpRequestInput } from "../src/services/http-client.ts";

const WORKSPACE = "01910000-0000-7000-8000-000000000001";
const FLEET = "01910000-0000-7000-8000-000000000002";
const TURN = "019febb0-272b-78aa-aa3a-03f92e543014";
const TOKEN = Redacted.make("test-token");
const TURN_PATH = `/v1/workspaces/${WORKSPACE}/fleets/${FLEET}/turns/${TURN}`;

describe("steer recovery reads the admitted event directly", () => {
  test("fallback shares stream presentation and suppresses stale progress and repeated tools", async () => {
    const lines: string[] = [];
    const print = (line: string) => { lines.push(line); };
    const presentation = {
      activity: new ActivityPrinter(print),
      tools: new ToolActivityPrinter(print),
      lifecycle: new LifecycleActivityPrinter(print),
    };
    const progress = {activity_id: TURN, operation: "capture", phase: "uploading", provider: null, model: null,
      sequence: 10, completed: 2, total: 3, bytes: {acknowledged: 128, missing: 64, reused: 256}};
    const call = {name: "shell", call_id: "one", status: "succeeded", output_head: "checked"};
    presentation.activity.frame("durable_task_transfer_progress", {progress});
    presentation.tools.frame("tool_call_completed", call);
    const http = Layer.succeed(HttpClient, {request: <T>() => Effect.succeed({turn_id: TURN,
      status: TURN_STATUS.PROCESSED, durable_task_activity: {items: [{kind: "durable_task_transfer_progress",
        progress: {...progress, sequence: 9, completed: 1}}]}, tool_calls: {calls: [call]},
    } as T)});
    await Effect.runPromise(pollTurnTerminal(WORKSPACE, FLEET, TURN, TOKEN, undefined, presentation)
      .pipe(Effect.provide(Layer.merge(http, Layer.succeed(Output, outputDouble())))));
    expect(lines).toHaveLength(2);
    expect(lines[0]).toContain("128 bytes acknowledged");
    expect(lines[1]).toContain("checked");
  });

  test("JSON polling emits neither progress nor final-reply prose", async () => {
    const lines: string[] = [];
    const http = Layer.succeed(HttpClient, {
      request: <T>() => Effect.succeed({turn_id: TURN, status: TURN_STATUS.PROCESSED, response_text: "repair complete",
        durable_task_activity: {items: [{kind: "durable_task_transfer_progress", progress: {activity_id: TURN,
          operation: "capture", phase: "saved", provider: null, model: null, completed: 1, total: 1,
          bytes: {acknowledged: 128, missing: 0, reused: 64}}}]},
        tool_calls: {calls: [{name: "shell", call_id: "one", status: "succeeded", output_head: "checked"}]},
      } as T),
    });
    const output = Layer.succeed(Output, {...outputDouble({jsonMode: true}), info: (line: string) => Effect.sync(() => { lines.push(line); })});
    const outcome = await Effect.runPromise(pollTurnTerminal(WORKSPACE, FLEET, TURN, TOKEN)
      .pipe(Effect.provide(Layer.merge(http, output))));
    expect(outcome).toMatchObject({kind: STATUS_COMPLETE, status: TURN_STATUS.PROCESSED, savedTurn: {turn_id: TURN}});
    expect(lines).toEqual([]);
  });

  test("finds a UUID event without inferring its age or searching a bounded page", async () => {
    const requests: HttpRequestInput[] = [];
    const abort = new AbortController();
    const http = Layer.succeed(HttpClient, {
      request: <T>(input: HttpRequestInput) => Effect.sync(() => {
        requests.push(input);
        abort.abort();
        return { turn_id: TURN, status: TURN_STATUS.PROCESSED } as T;
      }),
    });
    const outcome = await Effect.runPromise(
      pollTurnTerminal(WORKSPACE, FLEET, TURN, TOKEN, abort.signal).pipe(Effect.provide(Layer.merge(http, Layer.succeed(Output, outputDouble())))),
    );
    expect(outcome).toEqual({ kind: STATUS_COMPLETE, status: TURN_STATUS.PROCESSED, turnId: TURN, savedTurn: {turn_id: TURN, status: TURN_STATUS.PROCESSED} });
    expect(requests).toHaveLength(1);
    expect(requests[0]).toMatchObject({path: TURN_PATH, token: TOKEN, signal: abort.signal});
  });

  test("encodes opaque event IDs as one path segment", async () => {
    const event = "provider/retry?attempt=2";
    const requests: HttpRequestInput[] = [];
    const abort = new AbortController();
    const http = Layer.succeed(HttpClient, {
      request: <T>(input: HttpRequestInput) => Effect.sync(() => {
        requests.push(input);
        abort.abort();
        return { turn_id: event, status: TURN_STATUS.PROCESSED } as T;
      }),
    });
    const outcome = await Effect.runPromise(
      pollTurnTerminal(WORKSPACE, FLEET, event, TOKEN, abort.signal).pipe(Effect.provide(Layer.merge(http, Layer.succeed(Output, outputDouble())))),
    );
    expect(outcome.kind).toBe(STATUS_COMPLETE);
    expect(requests[0]?.path).toBe(`/v1/workspaces/${WORKSPACE}/fleets/${FLEET}/turns/provider%2Fretry%3Fattempt%3D2`);
  });

  test.each([
    { turn_id: "another-event", status: TURN_STATUS.PROCESSED },
    { turn_id: TURN, status: "received" },
    { turn_id: TURN },
  ])("does not report unrelated, pending or incomplete data as completion: %j", async (row) => {
    const abort = new AbortController();
    const http = Layer.succeed(HttpClient, {
      request: <T>() => Effect.sync(() => { abort.abort(); return row as T; }),
    });
    const outcome = await Effect.runPromise(
      pollTurnTerminal(WORKSPACE, FLEET, TURN, TOKEN, abort.signal).pipe(Effect.provide(Layer.merge(http, Layer.succeed(Output, outputDouble())))),
    );
    expect(outcome).toEqual({ kind: STATUS_TIMEOUT });
  });

  test("cancellation before the first read sends no request", async () => {
    const abort = new AbortController();
    abort.abort();
    let requests = 0;
    const http = Layer.succeed(HttpClient, {
      request: <T>() => Effect.sync(() => { requests += 1; return {} as T; }),
    });
    const outcome = await Effect.runPromise(
      pollTurnTerminal(WORKSPACE, FLEET, TURN, TOKEN, abort.signal).pipe(Effect.provide(Layer.merge(http, Layer.succeed(Output, outputDouble())))),
    );
    expect(outcome).toEqual({ kind: STATUS_TIMEOUT });
    expect(requests).toBe(0);
  });

  test("backs off exponentially up to the cap and resets when activity or continuation advances", async () => {
    const NEXT_TURN = "019febb0-272b-78aa-aa3a-03f92e543015";
    const progress = {
      activity_id: TURN,
      operation: "capture",
      phase: "uploading",
      provider: null,
      model: null,
      sequence: 1,
      completed: 1,
      total: 2,
      bytes: { acknowledged: 64, missing: 64, reused: 0 },
    };
    const activity = { items: [{ kind: "durable_task_transfer_progress", progress }] };
    const replies: ReadonlyArray<Record<string, unknown>> = [
      { turn_id: TURN, status: "received" },
      { turn_id: TURN, status: "received" },
      { turn_id: TURN, status: "received" },
      { turn_id: TURN, status: "received" },
      { turn_id: TURN, status: "received" },
      { turn_id: TURN, status: "received", durable_task_activity: activity },
      { turn_id: TURN, status: "received", durable_task_activity: activity },
      { turn_id: TURN, status: TURN_STATUS.WAITING, continued_by_turn_id: NEXT_TURN },
      { turn_id: NEXT_TURN, status: "received" },
      { turn_id: NEXT_TURN, status: TURN_STATUS.PROCESSED },
    ];
    let index = 0;
    const delays: number[] = [];
    const http = Layer.succeed(HttpClient, {
      request: <T>() => Effect.sync(() => replies[index++] as T),
    });
    const outcome = await Effect.runPromise(
      pollTurnTerminal(
        WORKSPACE,
        FLEET,
        TURN,
        TOKEN,
        undefined,
        undefined,
        FALLBACK_POLL_MS,
        async (ms) => { delays.push(ms); },
      ).pipe(Effect.provide(Layer.merge(http, Layer.succeed(Output, outputDouble())))),
    );
    expect(outcome).toMatchObject({ kind: STATUS_COMPLETE, status: TURN_STATUS.PROCESSED, turnId: NEXT_TURN });
    expect(delays).toEqual([
      FALLBACK_POLL_MS,
      FALLBACK_POLL_MS * 2,
      FALLBACK_POLL_MS * 4,
      FALLBACK_POLL_BACKOFF_CAP_MS,
      FALLBACK_POLL_BACKOFF_CAP_MS,
      FALLBACK_POLL_MS,
      FALLBACK_POLL_MS * 2,
      FALLBACK_POLL_MS,
    ]);
  });

  test("caps a 60s stalled run to 8 polls instead of 41 fixed-interval polls", async () => {
    const abort = new AbortController();
    let polls = 0;
    let elapsedMs = 0;
    const http = Layer.succeed(HttpClient, {
      request: <T>() => Effect.sync(() => {
        polls += 1;
        return { turn_id: TURN, status: "received" } as T;
      }),
    });
    const outcome = await Effect.runPromise(
      pollTurnTerminal(
        WORKSPACE,
        FLEET,
        TURN,
        TOKEN,
        abort.signal,
        undefined,
        FALLBACK_POLL_MS,
        async (ms) => {
          elapsedMs += ms;
          if (elapsedMs >= 60_000) abort.abort();
        },
      ).pipe(Effect.provide(Layer.merge(http, Layer.succeed(Output, outputDouble())))),
    );
    expect(outcome).toEqual({ kind: STATUS_TIMEOUT });
    expect(polls).toBe(8);
  });
});
