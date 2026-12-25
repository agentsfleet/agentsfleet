import { durableTaskDetail, HEAD, INSTANT } from "./helpers-steered-work.ts";
import { ServerError } from "../src/errors/index.ts";
import { expect, test } from "bun:test";
import { Effect, Layer, Redacted } from "effect";
import { readSteeredWork } from "../src/commands/fleet/steer-work.ts";
import { HttpClient, type HttpRequestInput } from "../src/services/http-client.ts";
import { Output } from "../src/services/output.ts";
import { outputDouble } from "./helpers-output-double.ts";

const WORKSPACE = "01910000-0000-7000-8000-000000000001";
const FLEET = "01910000-0000-7000-8000-000000000002";
const TURN = "01910000-0000-7000-8000-000000000003";
const DURABLE_TASK_A = "01910000-0000-7000-8000-000000000004";
const DURABLE_TASK_B = "01910000-0000-7000-8000-000000000005";
const TOKEN = Redacted.make("test-token");

test("saved work selects the last occurrence, not the last distinct task identity", async () => {
  const requests: HttpRequestInput[] = [];
  const lines: string[] = [];
  const http = Layer.succeed(HttpClient, {request: <T>(input: HttpRequestInput) => Effect.sync(() => {
    requests.push(input);
    return (requests.length === 1 ? {turn_id: TURN, durable_task_activity: {
      items: [DURABLE_TASK_A, DURABLE_TASK_B, DURABLE_TASK_A].map(durable_task_id => ({progress: {durable_task_id}})),
    }} : {}) as T;
  })});
  const output = Layer.succeed(Output, {...outputDouble(), info: (line: string) => Effect.sync(() => { lines.push(line); })});
  await Effect.runPromise(readSteeredWork(WORKSPACE, FLEET, TURN, TOKEN).pipe(Effect.provide(Layer.merge(http, output))));
  expect(requests.map(request => request.path)).toEqual([
    `/v1/workspaces/${WORKSPACE}/fleets/${FLEET}/turns/${TURN}`,
    `/v1/workspaces/${WORKSPACE}/fleets/${FLEET}/durable_tasks/${DURABLE_TASK_A}`,
  ]);
  // An incompatible detail is reported without admitting/resending any work.
  expect(lines).toEqual(["Saved work details could not be refreshed. The admitted request was not resent."]);
});

test("saved work is found however many activities came after it", async () => {
  const requests: HttpRequestInput[] = [];
  const items = [{progress: {durable_task_id: DURABLE_TASK_A}}, ...Array.from({length: 500}, () => ({progress: {}}))];
  const http = Layer.succeed(HttpClient, {request: <T>(input: HttpRequestInput) => Effect.sync(() => {
    requests.push(input);
    return (requests.length === 1 ? {turn_id: TURN, durable_task_activity: {items}} : durableTaskDetail()) as T;
  })});
  await Effect.runPromise(readSteeredWork(WORKSPACE, FLEET, TURN, TOKEN).pipe(Effect.provide(
    Layer.merge(http, Layer.succeed(Output, outputDouble())),
  )));
  expect(requests[1]?.path).toEndWith(`/durable_tasks/${DURABLE_TASK_A}`);
  // The saved record is read as it came: finding the task must not turn it round.
  expect(items[0]).toEqual({progress: {durable_task_id: DURABLE_TASK_A}});
});

test("JSON mode does not make presentation-only detail requests", async () => {
  let requests = 0;
  const http = Layer.succeed(HttpClient, {request: <T>() => Effect.sync(() => { requests++; return {} as T; })});
  await Effect.runPromise(readSteeredWork(WORKSPACE, FLEET, TURN, TOKEN).pipe(Effect.provide(
    Layer.merge(http, Layer.succeed(Output, outputDouble({jsonMode: true}))),
  )));
  expect(requests).toBe(0);
});

test("saved work replays an owned trace only when the caller has not already read it", async () => {
  const trace = {calls: [{name: "shell"}]};
  const saved = {turn_id: TURN, tool_calls: trace};
  const observed: unknown[] = [];
  const http = Layer.succeed(HttpClient, {request: <T>() => Effect.succeed(saved as T)});
  const provider = Layer.merge(http, Layer.succeed(Output, outputDouble()));
  for (const alreadyRead of [undefined, saved]) {
    await Effect.runPromise(readSteeredWork(WORKSPACE, FLEET, TURN, TOKEN, undefined, alreadyRead,
      recorded => { observed.push(recorded); }).pipe(Effect.provide(provider)));
  }
  expect(observed).toEqual([trace]);
});

test("successful readback validates saved task detail and presents the reviewed dependency", async () => {
  const requests: HttpRequestInput[] = [];
  const lines: string[] = [];
  const detail = durableTaskDetail();
  const http = Layer.succeed(HttpClient, {request: <T>(input: HttpRequestInput) => Effect.sync(() => {
    requests.push(input);
    return (requests.length === 1 ? {turn_id: TURN, durable_task_activity: {items: [
      {progress: {durable_task_id: DURABLE_TASK_A}}, null, {}, {progress: null}, {progress: {durable_task_id: 2}}, {progress: {durable_task_id: "invalid"}},
    ]}} : {...detail, dependency: {active: false, head: HEAD, updated_at: INSTANT, checks: []}}) as T;
  })});
  const output = Layer.succeed(Output, {...outputDouble(), info: (line: string) => Effect.sync(() => {lines.push(line);})});
  await Effect.runPromise(readSteeredWork(WORKSPACE, FLEET, TURN, TOKEN).pipe(Effect.provide(Layer.merge(http, output))));
  expect(lines.join("\n")).toContain(`Saved check results at ${HEAD}`);
  expect(requests).toHaveLength(2);
  for (const request of requests) expect(request.method ?? "GET").toBe("GET");
});

test.each([null, {turn_id: "another-event"}, {turn_id: TURN}, {turn_id: TURN, durable_task_activity: {}},
  {turn_id: TURN, durable_task_activity: {items: []}}])("unowned or absent activity cannot select or invent a task: %j", async saved => {
  let requests = 0;
  const lines: string[] = [];
  const http = Layer.succeed(HttpClient, {request: <T>() => Effect.sync(() => {requests++; return saved as T;})});
  const output = Layer.succeed(Output, {...outputDouble(), info: (line: string) => Effect.sync(() => {lines.push(line);})});
  await Effect.runPromise(readSteeredWork(WORKSPACE, FLEET, TURN, TOKEN).pipe(Effect.provide(Layer.merge(http, output))));
  expect(requests).toBe(1);
  expect(lines).toEqual([]);
});

test("cancellation before or during the event read prevents a task request", async () => {
  for (const before of [true, false]) {
    const owner = new AbortController();
    let requests = 0;
    if (before) owner.abort();
    const http = Layer.succeed(HttpClient, {request: <T>() => Effect.sync(() => {
      requests++; owner.abort();
      return {turn_id: TURN, durable_task_activity: {items: [{progress: {durable_task_id: DURABLE_TASK_A}}]}} as T;
    })});
    await Effect.runPromise(readSteeredWork(WORKSPACE, FLEET, TURN, TOKEN, owner.signal).pipe(Effect.provide(
      Layer.merge(http, Layer.succeed(Output, outputDouble())),
    )));
    expect(requests).toBe(before ? 0 : 1);
  }
});

test("aborted uncertain reads stay silent while ordinary failures explain that no work was resent", async () => {
  for (const abort of [true, false]) {
    const owner = new AbortController();
    const lines: string[] = [];
    let requests = 0;
    const http = Layer.succeed(HttpClient, {request: () => Effect.sync(() => {
      requests++;
      if (abort) owner.abort();
    }).pipe(Effect.flatMap(() => Effect.fail(new ServerError({code: "UNAVAILABLE", detail: "offline", status: 503,
      requestId: null, suggestion: "Retry", transient: true}))))});
    const output = Layer.succeed(Output, {...outputDouble(), info: (line: string) => Effect.sync(() => {lines.push(line);})});
    await Effect.runPromise(readSteeredWork(WORKSPACE, FLEET, TURN, TOKEN, owner.signal).pipe(Effect.provide(Layer.merge(http, output))));
    expect(requests).toBe(1);
    expect(lines).toEqual(abort ? [] : ["Saved work details could not be refreshed. The admitted request was not resent."]);
  }
});
