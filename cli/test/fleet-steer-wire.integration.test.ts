import { expect, test } from "bun:test";
import { Cause, Effect, Exit, Option } from "effect";
import { steerEffectFromArgs } from "../src/commands/fleet/steer.ts";
import { streamGet } from "../src/lib/sse.ts";
import { httpClientLayer, type HttpRequestInput } from "../src/services/http-client.ts";
import { cliConfigFromValuesLayer } from "../src/services/config.ts";
import { NetworkError } from "../src/errors/index.ts";
import { FLEET_ID, TURN_ID, OTHER_TURN_ID, POST, makeLayer, makeRecorder, nullOutput, streamFrom } from "./helpers-fleet-steer.ts";

const SAVED = "Recovered from the saved turn";
const BAD = "must stay hidden";
const done = {turn_id: TURN_ID, status: "processed"};
const frame = (type: string, data: unknown) => "event: " + type + "\r\ndata: " + JSON.stringify(data) + "\r\n\r\n";
const chunk = (seq: number, text: string, changes: object = {}) => frame("chunk", {
  turn_id: TURN_ID, fencing_token: "1", text, text_kind: "answer",
  stream_start: seq === 0, stream_contiguous: true, stream_seq: seq, ...changes,
});
const stale = frame("turn_complete", {...done, final_reply: BAD});

// Drive the real SSE decoder, pre-ack buffer, steer command and saved-turn read.
// Only the HTTP boundaries are doubles. Count writes so recovery cannot resend.
async function run(open: () => Response, saved: unknown = {...done, response_text: SAVED}) {
  const rec = makeRecorder();
  const result = await Effect.runPromiseExit(steerEffectFromArgs(FLEET_ID, "go", {}, {
    stdin: streamFrom([], false), stdout: nullOutput(), pollIntervalMs: 1,
    streamGet: (url, headers, cb, options) => streamGet(url, headers, cb, {...options, fetchImpl: async () => open()}),
  }).pipe(Effect.provide(makeLayer(rec, <T>(input: HttpRequestInput) =>
    (input.method === POST ? {turn_id: TURN_ID} : saved) as T))));
  expect(rec.requests.filter(r => r.method === POST)).toHaveLength(1);
  const reads = rec.requests.filter(r => r.method !== POST);
  for (const read of reads) expect(read.path.endsWith("/turns/" + TURN_ID)).toBe(true);
  const output = rec.stdout.join("\n");
  expect(output).not.toContain(BAD);
  return {result, output, reads};
}

async function recovered(open: () => Response) {
  const {result, output, reads} = await run(open);
  expect(Exit.isSuccess(result)).toBe(true);
  expect(output.split(SAVED)).toHaveLength(2);
  expect(reads).toHaveLength(1);
}

test("fully offline steer makes one send attempt and no speculative detail read", async () => {
  const calls: string[] = [];
  const offline = async (_url: string, init?: RequestInit): Promise<Response> => {
    calls.push(init?.method ?? "GET");
    throw Object.assign(new TypeError("network unavailable"), {code: "ENETUNREACH"});
  };
  const config = cliConfigFromValuesLayer({apiUrl: "https://api.test.local", fetchImpl: offline});
  const rec = makeRecorder();
  const exit = await Effect.runPromiseExit(steerEffectFromArgs(FLEET_ID, "go", {}, {
    stdin: streamFrom([], false), stdout: nullOutput(),
    streamGet: (url, headers, cb, options) => streamGet(url, headers, cb, {...options, fetchImpl: offline}),
  }).pipe(Effect.provide(httpClientLayer), Effect.provide(config), Effect.provide(makeLayer(rec))));
  const error = Exit.isFailure(exit) ? Option.getOrNull(Cause.findErrorOption(exit.cause)) : null;
  expect(error).toBeInstanceOf(NetworkError);
  expect(calls).toEqual(["GET", POST]);
  expect(rec.stdout).toEqual([]);
});

test.each(["ENETUNREACH", "EHOSTUNREACH", "ENOTFOUND", "ECONNREFUSED", "ECONNRESET"])(
  "a failed stream open (%s) recovers the one admitted turn", async code => {
    await recovered(() => { throw Object.assign(new TypeError("offline"), {code}); });
  });

test.each([401, 403, 429, 503])("a refused stream (%i) consults the authorized detail path", async status => {
  await recovered(() => new Response(BAD, {status}));
});

test("a connection reset during a partial frame reads the saved turn", async () => {
  await recovered(() => new Response(new ReadableStream<Uint8Array>({
    start(c) {c.enqueue(new TextEncoder().encode(chunk(0, "start") + stale.slice(0, -4)));},
    pull(c) {c.error(new TypeError("connection reset"));},
  })));
});

test.each([
  ["null data", frame("turn_complete", null)],
  ["array data", frame("turn_complete", [done])],
  ["invalid JSON", "event: turn_complete\ndata: {bad\n\n"],
  ["truncated completion", stale.slice(0, -2)],
  ["empty body", ""],
  ["foreign completion", frame("turn_complete", {...done, turn_id: OTHER_TURN_ID, final_reply: BAD})],
  ["bad status", frame("turn_complete", {...done, status: BAD})],
  ["missing status", frame("turn_complete", {turn_id: TURN_ID, final_reply: BAD})],
  ["pending status", frame("turn_complete", {...done, status: "received", final_reply: BAD})],
  ["malformed final reply", frame("turn_complete", {...done, final_reply: {text: BAD}})],
  ["access revoked", frame("access_revoked", {}) + stale],
  ["duplicate", chunk(0, "a") + chunk(0, BAD) + stale],
  ["gap", chunk(0, "a") + chunk(2, BAD) + stale],
  ["missing start", chunk(0, BAD, {stream_start: false}) + stale],
  ["broken continuity", chunk(0, BAD, {stream_contiguous: false}) + stale],
  ["null text", chunk(0, BAD, {text: null}) + stale],
  ["wrong kind", chunk(0, BAD, {text_kind: "internal"}) + stale],
  ["lost sequence metadata", chunk(0, "a") + frame("chunk", {turn_id: TURN_ID, fencing_token: "1", text: BAD}) + stale],
])("steer recovers %s without publishing an untrusted ending", async (_name, wire) => {
  await recovered(() => new Response(wire));
});

test("reasoning takes an ordinal without printing and a fresh attempt restarts at zero", async () => {
  const wire = chunk(0, BAD, {text_kind: "reasoning"}) + chunk(1, "visible")
    + chunk(0, "restarted", {fencing_token: "2"}) + chunk(2, BAD)
    + frame("turn_complete", {...done, final_reply: "restarted"}) + stale;
  const {result, output} = await run(() => new Response(wire));
  expect(Exit.isSuccess(result)).toBe(true);
  expect(output).toContain("visible");
  expect(output).toContain("restarted");
  expect(output).not.toContain(SAVED);
});

test("an omitted oversized reply is restored from the existing tool read exactly once", async () => {
  const {result, reads, output} = await run(() => new Response(chunk(0, "partial") + frame("turn_complete", {...done, final_reply: null})));
  expect(Exit.isSuccess(result)).toBe(true);
  expect(reads).toHaveLength(1);
  expect(output.split(SAVED)).toHaveLength(2);
});

test("only the active completion can announce an effort change, even when the reply needs recovery", async () => {
  const foreign = frame("turn_complete", { ...done, turn_id: OTHER_TURN_ID, effort_fallback: { requested: "max" } });
  const effort_fallback = { requested: "medium", default_level: "high" };
  const wire = foreign + chunk(0, "partial") + frame("turn_complete", { ...done, final_reply: null, effort_fallback }) + stale;
  const { result, reads, output } = await run(() => new Response(wire), { ...done, response_text: SAVED, effort_fallback });
  expect(Exit.isSuccess(result)).toBe(true);
  expect(reads).toHaveLength(1);
  expect(output).not.toContain("Max is unavailable");
  expect(output.split("Medium is unavailable. Used model default (High).")).toHaveLength(2);
  expect(output.split(SAVED)).toHaveLength(2);
});

test.each([null, {turn_id: OTHER_TURN_ID, status: "processed", response_text: BAD},
  {...done, response_text: [BAD]}, {...done, status: BAD}])(
  "repeated invalid detail responses stop with a structured error for %j", async invalid => {
    const {result, reads} = await run(() => new Response(""), invalid);
    const error = Exit.isFailure(result) ? Option.getOrNull(Cause.findErrorOption(result.cause)) : null;
    expect(error).toMatchObject({status: 502, code: "BAD_RESPONSE"});
    expect(reads).toHaveLength(2);
  });
