// @vitest-environment node
// The same-origin steer proxy at
// app/live/v1/workspaces/[workspaceId]/fleets/[fleetId]/messages. It mints the
// bearer, so it is the trust boundary a Server Action's origin check used to
// be: these pin what it refuses before the mint, and what it passes through
// after. Node's own `Request`, because a browser-like one would refuse to let
// a test set `Origin` and `Host`.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CHAT_BODY_LIMIT_BYTES, TEXT_BODY_LIMIT_BYTES } from "@/lib/api/body-limits";
import { ApiError } from "@/lib/api/errors";
import { steerMessagesUrl } from "@/lib/api/fleets-types";
import { ERROR_CODE } from "@/lib/errors";
import nextConfig from "../next.config";

const { getTokenFn, steerFleetMock } = vi.hoisted(() => ({ getTokenFn: vi.fn(), steerFleetMock: vi.fn() }));
vi.mock("@clerk/nextjs/server", () => ({ auth: () => Promise.resolve({ getToken: getTokenFn }) }));
vi.mock("@/lib/api/fleets", () => ({ steerFleet: steerFleetMock }));

import { POST } from "../app/live/v1/workspaces/[workspaceId]/fleets/[fleetId]/messages/route";

const APP_HOST = "app.example.test";
const APP_ORIGIN = `https://${APP_HOST}`;
const WS = "ws_1";
const FLEET = "fleet_1";
const TOKEN = "api_jwt_token";
const OPERATION_ID = "0190a3b4-0000-7000-8000-000000000001";
const STEER = { message: "deploy the canary", operation_id: OPERATION_ID };
const ACCEPTED = { status: "accepted", turn_id: "1790573387481-566", replayed: false };
const JSON_TYPE = "application/json";
// pin test: the statuses are the route's answers to the browser.
const HTTP = { ACCEPTED: 202, BAD_REQUEST: 400, UNAUTHORIZED: 401, FORBIDDEN: 403, CONFLICT: 409, TOO_LARGE: 413, NOT_JSON: 415, BAD_GATEWAY: 502 } as const;
const PROBLEM_TYPE = "application/problem+json";
// The ceiling the daemon holds a message to, in characters.
const MESSAGE_CEILING_CHARS = 1_048_576;
// What the stubbed mint and daemon take, in milliseconds.
const AUTH_TAKES_MS = 12;
const UPSTREAM_TAKES_MS = 40;
// A timer may fire inside the millisecond it was due, so a measured duration
// can read just under its delay.
const TIMER_SLACK_MS = 1;
const SERVER_TIMING_METRIC = /^(\w+);dur=(\d+(?:\.\d+)?)$/;

function after<T>(ms: number, value: T): Promise<T> {
  return new Promise((resolve) => setTimeout(() => resolve(value), ms));
}

function failsAfter(ms: number, error: unknown): Promise<never> {
  return new Promise((_resolve, reject) => setTimeout(() => reject(error), ms));
}

// The `Server-Timing` metrics on `res`, by name, in milliseconds.
function serverTiming(res: Response): Map<string, number> {
  const header = res.headers.get("server-timing") ?? "";
  const metrics = new Map<string, number>();
  for (const metric of header.split(",").map((part) => part.trim()).filter(Boolean)) {
    const match = SERVER_TIMING_METRIC.exec(metric);
    expect(match, `a metric the route writes: ${metric}`).not.toBeNull();
    if (match?.[1] && match[2]) metrics.set(match[1], Number(match[2]));
  }
  return metrics;
}

type Init = { headers?: Record<string, string>; body?: BodyInit | null };

function steerRequest({ headers = {}, body = JSON.stringify(STEER) }: Init = {}): Request {
  return new Request(`http://${APP_HOST}${steerMessagesUrl(WS, FLEET)}`, {
    method: "POST",
    headers: { Origin: APP_ORIGIN, Host: APP_HOST, "Content-Type": JSON_TYPE, ...headers },
    body,
    duplex: "half",
  } as RequestInit);
}

function post(req: Request, workspaceId = WS, fleetId = FLEET): Promise<Response> {
  return POST(req, { params: Promise.resolve({ workspaceId, fleetId }) });
}

async function expectRefused(res: Response, status: number): Promise<void> {
  expect(res.status).toBe(status);
  expect(res.headers.get("cache-control")).toBe("no-store");
  expect(res.headers.get("content-type")).toBe(PROBLEM_TYPE);
  expect(steerFleetMock).not.toHaveBeenCalled();
}

beforeEach(() => {
  getTokenFn.mockResolvedValue(TOKEN);
});

// Reset, not cleared: an answer queued for a request a test refused must not
// reach the next test.
afterEach(() => {
  vi.resetAllMocks();
});

describe("steer route — what it refuses before minting", () => {
  it("test_steer_route_refuses_a_foreign_origin: refuses a POST with no Origin, an opaque one, a foreign one, or one that is not a URL", async () => {
    const origins = [undefined, "null", "https://evil.example", "not a url"];
    for (const origin of origins) {
      const req = steerRequest();
      if (origin === undefined) req.headers.delete("origin");
      else req.headers.set("origin", origin);
      await expectRefused(await post(req), HTTP.FORBIDDEN);
    }
    expect(getTokenFn).not.toHaveBeenCalled();
  });

  it("reads this app's host as Next reads it: the proxy's forwarded host first", async () => {
    steerFleetMock.mockResolvedValueOnce(ACCEPTED);
    const behindProxy = steerRequest({ headers: { Host: "internal:3000", "X-Forwarded-Host": `${APP_HOST}, edge.example` } });
    expect((await post(behindProxy)).status).toBe(HTTP.ACCEPTED);
    steerFleetMock.mockClear();
    const spoofed = steerRequest({ headers: { "X-Forwarded-Host": "evil.example" } });
    await expectRefused(await post(spoofed), HTTP.FORBIDDEN);
  });

  it("reads this app's host off the request URL when no Host header arrives", async () => {
    steerFleetMock.mockResolvedValueOnce(ACCEPTED);
    const hostless = steerRequest();
    hostless.headers.delete("host");
    expect((await post(hostless)).status).toBe(HTTP.ACCEPTED);
  });

  it("refuses dot-only path segments", async () => {
    for (const [ws, fleet] of [["..", FLEET], [WS, "."]] as const) {
      await expectRefused(await post(steerRequest(), ws, fleet), HTTP.BAD_REQUEST);
    }
  });

  it("refuses a body that is not JSON by its type, before reading it", async () => {
    await expectRefused(await post(steerRequest({ headers: { "Content-Type": "text/plain" } })), HTTP.NOT_JSON);
    const untyped = steerRequest();
    untyped.headers.delete("content-type");
    await expectRefused(await post(untyped), HTTP.NOT_JSON);
  });

  it("refuses a body larger than the daemon reads, declared or streamed", async () => {
    const tooLong = "x".repeat(CHAT_BODY_LIMIT_BYTES + 1);
    // Declared: refused on the header, before a byte of the body is read.
    const declared = steerRequest({ headers: { "Content-Length": String(tooLong.length) } });
    await expectRefused(await post(declared), HTTP.TOO_LARGE);
    expect(declared.bodyUsed).toBe(false);
    const streamed = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(new TextEncoder().encode(tooLong));
        controller.close();
      },
    });
    await expectRefused(await post(steerRequest({ body: streamed })), HTTP.TOO_LARGE);
  });

  it("refuses a body that is not a steer: not JSON, no body, a missing field, or an extra one", async () => {
    const bodies = ["{not json", null, JSON.stringify({ message: "m" }), JSON.stringify({ ...STEER, sender: "someone" })];
    for (const body of bodies) await expectRefused(await post(steerRequest({ body })), HTTP.BAD_REQUEST);
  });

  it("refuses malformed reply destinations before minting", async () => {
    for (const reply_to_fleet_id of ["foreign/fleets/name", "", false, {name: "other"}]) {
      const body = JSON.stringify({...STEER, reply_to_fleet_id});
      await expectRefused(await post(steerRequest({body})), HTTP.BAD_REQUEST);
    }
    expect(getTokenFn).not.toHaveBeenCalled();
  });

  it("refuses invalid stored upload references before minting", async () => {
    const body = JSON.stringify({...STEER, upload_ids: ["not-an-upload-id"]});
    await expectRefused(await post(steerRequest({body})), HTTP.BAD_REQUEST);
    expect(getTokenFn).not.toHaveBeenCalled();
  });

  it("answers 401 without calling the daemon when nobody is signed in", async () => {
    getTokenFn.mockResolvedValueOnce(null);
    const res = await post(steerRequest());
    await expectRefused(res, HTTP.UNAUTHORIZED);
    expect(await res.json()).toMatchObject({ error_code: ERROR_CODE.AUTH_401 });
  });
});

describe("steer route — what it passes on", () => {
  it("forwards the origin fleet inside the steer without changing the target workspace or recipient", async () => {
    steerFleetMock.mockResolvedValueOnce(ACCEPTED);
    const addressed = {...STEER, reply_to_fleet_id: "0199a801-1000-7000-8000-0000000000a0"};
    expect((await post(steerRequest({body: JSON.stringify(addressed)}))).status).toBe(HTTP.ACCEPTED);
    expect(steerFleetMock).toHaveBeenCalledExactlyOnceWith(WS, FLEET, addressed, TOKEN);
  });

  it("forwards a recipient's retry with its own uploads and the original return address", async () => {
    steerFleetMock.mockResolvedValueOnce(ACCEPTED);
    const retry = {...STEER, message: "@charlie check", reply_to_fleet_id: "0199a801-1000-7000-8000-0000000000a0",
      upload_ids: ["0199a801-1000-7000-8000-0000000000f0"]};
    expect((await post(steerRequest({body: JSON.stringify(retry)}))).status).toBe(HTTP.ACCEPTED);
    expect(steerFleetMock).toHaveBeenCalledExactlyOnceWith(WS, FLEET, retry, TOKEN);
  });

  it("forwards each attachment with the same operation id", async () => {
    steerFleetMock.mockResolvedValueOnce(ACCEPTED);
    const message = {...STEER, images: [{media_type: "image/png", data: "iVBORw0KGgo="}]};
    const response = await post(steerRequest({body: JSON.stringify(message)}));
    expect(response.status).toBe(HTTP.ACCEPTED);
    expect(steerFleetMock).toHaveBeenCalledExactlyOnceWith(WS, FLEET, message, TOKEN);
  });

  it("mints the bearer and answers the daemon's 202, uncached", async () => {
    steerFleetMock.mockResolvedValueOnce(ACCEPTED);
    const res = await post(steerRequest({ headers: { "Content-Type": "application/json; charset=utf-8" } }));
    expect(res.status).toBe(HTTP.ACCEPTED);
    expect(res.headers.get("cache-control")).toBe("no-store");
    expect(await res.json()).toEqual(ACCEPTED);
    expect(steerFleetMock).toHaveBeenCalledExactlyOnceWith(WS, FLEET, STEER, TOKEN);
  });

  it("takes a message at the daemon's ceiling and passes it on whole", async () => {
    steerFleetMock.mockResolvedValueOnce(ACCEPTED);
    const longest = { message: "x".repeat(MESSAGE_CEILING_CHARS), operation_id: OPERATION_ID };
    expect((await post(steerRequest({ body: JSON.stringify(longest) }))).status).toBe(HTTP.ACCEPTED);
    expect(steerFleetMock).toHaveBeenCalledWith(WS, FLEET, longest, TOKEN);
  });

  it("takes a body of exactly the daemon's limit", async () => {
    steerFleetMock.mockResolvedValueOnce(ACCEPTED);
    const envelope = JSON.stringify({ message: "", operation_id: OPERATION_ID }).length;
    const exact = { message: "x".repeat(TEXT_BODY_LIMIT_BYTES - envelope), operation_id: OPERATION_ID };
    const body = JSON.stringify(exact);
    expect(body.length).toBe(TEXT_BODY_LIMIT_BYTES);
    expect((await post(steerRequest({ body }))).status).toBe(HTTP.ACCEPTED);
    expect(steerFleetMock).toHaveBeenCalledWith(WS, FLEET, exact, TOKEN);
  });

  it("passes the daemon's refusal through with its status, code and request id", async () => {
    steerFleetMock.mockRejectedValueOnce(new ApiError("conflict", HTTP.CONFLICT, ERROR_CODE.AGENTSFLEET_OPERATION_CONFLICT, "req_1"));
    const res = await post(steerRequest());
    expect(res.status).toBe(HTTP.CONFLICT);
    expect(res.headers.get("content-type")).toBe(PROBLEM_TYPE);
    expect(await res.json()).toEqual({ detail: "conflict", error_code: ERROR_CODE.AGENTSFLEET_OPERATION_CONFLICT, request_id: "req_1" });
  });

  it("answers 502 for anything that is not the daemon answering", async () => {
    steerFleetMock.mockRejectedValueOnce(new ApiError("request cancelled before its first attempt", 0, "CANCELLED"));
    expect((await post(steerRequest())).status).toBe(HTTP.BAD_GATEWAY);
    steerFleetMock.mockRejectedValueOnce(new TypeError("fetch failed"));
    const res = await post(steerRequest());
    expect(res.status).toBe(HTTP.BAD_GATEWAY);
    expect(await res.json()).not.toHaveProperty("error_code");
  });

  it("is served outside every rewrite's prefix", async () => {
    const rewrites = await nextConfig.rewrites?.();
    const rules = Array.isArray(rewrites) ? rewrites : (rewrites?.beforeFiles ?? []);
    const url = steerMessagesUrl(WS, FLEET);
    for (const rule of rules) expect(url.startsWith(String(rule.source).split("/:")[0] + "/")).toBe(false);
    expect(rules.length).toBeGreaterThan(0);
  });
});

describe("steer route — what it says it spent", () => {
  it("test_steer_route_answers_server_timing: names auth and upstream, each at least what it took", async () => {
    getTokenFn.mockImplementationOnce(() => after(AUTH_TAKES_MS, TOKEN));
    steerFleetMock.mockImplementationOnce(() => after(UPSTREAM_TAKES_MS, ACCEPTED));
    const res = await post(steerRequest());
    expect(res.status).toBe(HTTP.ACCEPTED);
    const timing = serverTiming(res);
    expect([...timing.keys()]).toEqual(["auth", "upstream"]);
    expect(timing.get("auth")).toBeGreaterThanOrEqual(AUTH_TAKES_MS - TIMER_SLACK_MS);
    expect(timing.get("upstream")).toBeGreaterThanOrEqual(UPSTREAM_TAKES_MS - TIMER_SLACK_MS);
  });

  it("test_server_timing_never_changes_the_answer: a refusal and an unreachable daemon keep their status and body, with auth timed", async () => {
    const conflict = new ApiError("conflict", HTTP.CONFLICT, ERROR_CODE.AGENTSFLEET_OPERATION_CONFLICT, "req_1");
    steerFleetMock.mockImplementationOnce(() => failsAfter(UPSTREAM_TAKES_MS, conflict));
    const refused = await post(steerRequest());
    expect(refused.status).toBe(HTTP.CONFLICT);
    expect(refused.headers.get("content-type")).toBe(PROBLEM_TYPE);
    expect(await refused.json()).toEqual({ detail: "conflict", error_code: ERROR_CODE.AGENTSFLEET_OPERATION_CONFLICT, request_id: "req_1" });
    expect(serverTiming(refused).has("auth")).toBe(true);

    steerFleetMock.mockRejectedValueOnce(new TypeError("fetch failed"));
    const unreachable = await post(steerRequest());
    expect(unreachable.status).toBe(HTTP.BAD_GATEWAY);
    expect(await unreachable.json()).toEqual({ detail: "Upstream unreachable" });
    expect(serverTiming(unreachable).has("auth")).toBe(true);
  });

  it("times the mint alone when nobody is signed in, and nothing before the mint", async () => {
    getTokenFn.mockResolvedValueOnce(null);
    const unsigned = await post(steerRequest());
    expect(unsigned.status).toBe(HTTP.UNAUTHORIZED);
    expect([...serverTiming(unsigned).keys()]).toEqual(["auth"]);
    const foreign = steerRequest({ headers: { Origin: "https://evil.example" } });
    expect((await post(foreign)).headers.get("server-timing")).toBeNull();
  });
});
