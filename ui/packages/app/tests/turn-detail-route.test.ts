// Tests for the same-origin turn detail proxy route handler at
// app/live/v1/workspaces/[workspaceId]/fleets/[fleetId]/turns/[turnId].
//
// Same Clerk trust boundary as sse-route.test.ts (cookie-authed browser →
// Bearer-only backend), streaming one turn's saved row through. Coverage pins
// the auth, path guarding and error-passthrough behavior the chat's stall and
// replay reads depend on.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { getTokenFn } = vi.hoisted(() => ({ getTokenFn: vi.fn() }));

vi.mock("@clerk/nextjs/server", () => ({
  auth: () => Promise.resolve({ getToken: getTokenFn }),
}));

vi.mock("@/lib/api/client", () => ({
  API_ORIGIN: "https://api.example.test",
  request: vi.fn(),
}));

const fetchSpy = vi.fn();
const originalFetch = globalThis.fetch;

beforeEach(() => {
  vi.clearAllMocks();
  globalThis.fetch = fetchSpy as unknown as typeof fetch;
});

afterEach(() => {
  globalThis.fetch = originalFetch;
});

import { GET } from "../app/live/v1/workspaces/[workspaceId]/fleets/[fleetId]/turns/[turnId]/route";

const WS = "ws_1";
const FLEET = "fleet_1";
const TOKEN = "tk";
const HEADER_CONTENT_TYPE = "content-type";
const HEADER_CACHE_CONTROL = "cache-control";
const CONTENT_TYPE_JSON = "application/json";
const CONTENT_TYPE_TEXT = "text/plain";
const NO_STORE = "no-store";
const TURN_ID = "1790573387481-566";
const DOT_DOT = "..";
const NOT_FOUND_BODY = JSON.stringify({ error: "not found" });
const UPSTREAM_DETAIL = JSON.stringify({ turn_id: TURN_ID, status: "processed", response_text: "Done." });

function makeReq(signal?: AbortSignal): Request {
  return new Request("http://localhost/proxy", { method: "GET", signal });
}

function paramsOf(workspaceId: string, fleetId: string, turnId: string) {
  return { params: Promise.resolve({ workspaceId, fleetId, turnId }) };
}

function upstreamDetail(): Response {
  return new Response(UPSTREAM_DETAIL, { status: 200, headers: { [HEADER_CONTENT_TYPE]: CONTENT_TYPE_JSON } });
}

describe("turn detail route handler — auth", () => {
  it("rejects a dot-only segment in any of the three params before minting or calling upstream", async () => {
    // encodeURIComponent leaves '.' intact; a bare '..' segment would
    // dot-normalize inside fetch and steer the token at a different
    // upstream path.
    const cases = [[DOT_DOT, FLEET, TURN_ID], [WS, DOT_DOT, TURN_ID], [WS, FLEET, DOT_DOT], [WS, FLEET, "."]] as const;
    for (const [ws, fleet, turnId] of cases) {
      const res = await GET(makeReq(), paramsOf(ws, fleet, turnId));
      expect(res.status).toBe(400);
      expect(res.headers.get(HEADER_CACHE_CONTROL)).toBe(NO_STORE);
    }
    expect(fetchSpy).not.toHaveBeenCalled();
    expect(getTokenFn).not.toHaveBeenCalled();
  });
});

describe("turn detail route handler — authed proxying", () => {
  it("test_turn_detail_route_proxies_authed — mints the token, reads the one turn, and streams its row back", async () => {
    getTokenFn.mockResolvedValueOnce("api_jwt_token");
    fetchSpy.mockResolvedValueOnce(upstreamDetail());
    const res = await GET(makeReq(), paramsOf(WS, FLEET, TURN_ID));
    expect(getTokenFn).toHaveBeenCalledWith();
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    const [url, init] = fetchSpy.mock.calls[0]!;
    expect(url).toBe(`https://api.example.test/v1/workspaces/${WS}/fleets/${FLEET}/turns/${TURN_ID}`);
    const headers = (init as RequestInit).headers as Record<string, string>;
    expect(headers.Authorization).toBe("Bearer api_jwt_token");
    expect(headers.Accept).toBe(CONTENT_TYPE_JSON);
    expect(res.status).toBe(200);
    expect(res.headers.get(HEADER_CONTENT_TYPE)).toBe(CONTENT_TYPE_JSON);
    // Authed per-tenant JSON must never land in a shared cache.
    expect(res.headers.get(HEADER_CACHE_CONTROL)).toBe(NO_STORE);
    expect(await res.text()).toBe(UPSTREAM_DETAIL);
  });

  it("URL-encodes path parameters to defend against traversal", async () => {
    getTokenFn.mockResolvedValueOnce(TOKEN);
    fetchSpy.mockResolvedValueOnce(upstreamDetail());
    await GET(makeReq(), paramsOf("ws/../admin", "fleet 1", "evt?x=1"));
    const [url] = fetchSpy.mock.calls[0]!;
    expect(url).toBe("https://api.example.test/v1/workspaces/ws%2F..%2Fadmin/fleets/fleet%201/turns/evt%3Fx%3D1");
  });

});

describe("turn detail route handler — upstream errors", () => {
  it("test_event_detail_route_upstream_error_passthrough — a non-2xx upstream passes through with its status and JSON body", async () => {
    getTokenFn.mockResolvedValueOnce(TOKEN);
    fetchSpy.mockResolvedValueOnce(
      new Response(NOT_FOUND_BODY, { status: 404, headers: { [HEADER_CONTENT_TYPE]: CONTENT_TYPE_JSON } }),
    );
    const res = await GET(makeReq(), paramsOf(WS, FLEET, TURN_ID));
    expect(res.status).toBe(404);
    expect(res.headers.get(HEADER_CONTENT_TYPE)).toBe(CONTENT_TYPE_JSON);
    expect(res.headers.get(HEADER_CACHE_CONTROL)).toBe(NO_STORE);
    expect(await res.text()).toBe(NOT_FOUND_BODY);
  });

  it("never reflects an upstream error under a markup-capable content type", async () => {
    getTokenFn.mockResolvedValueOnce(TOKEN);
    fetchSpy.mockResolvedValueOnce(
      new Response("<script>alert(1)</script>", { status: 500, headers: { [HEADER_CONTENT_TYPE]: "text/html" } }),
    );
    const res = await GET(makeReq(), paramsOf(WS, FLEET, TURN_ID));
    expect(res.status).toBe(500);
    expect(res.headers.get(HEADER_CONTENT_TYPE)).toBe(CONTENT_TYPE_TEXT);
  });

  it("returns 502 when the upstream fetch rejects and falls back on empty or unreadable error bodies", async () => {
    getTokenFn.mockResolvedValue(TOKEN);
    fetchSpy.mockRejectedValueOnce(new Error("connect ECONNREFUSED"));
    const unreachable = await GET(makeReq(), paramsOf(WS, FLEET, TURN_ID));
    expect(unreachable.status).toBe(502);
    expect(unreachable.headers.get(HEADER_CACHE_CONTROL)).toBe(NO_STORE);
    expect(await unreachable.json()).toEqual({ error: "Upstream unreachable" });

    const broken = new Response(null, { status: 503 });
    Object.defineProperty(broken, "text", { value: () => Promise.reject(new Error("read failed")) });
    fetchSpy.mockResolvedValueOnce(broken);
    const unreadable = await GET(makeReq(), paramsOf(WS, FLEET, TURN_ID));
    expect(unreadable.status).toBe(503);
    expect(unreadable.headers.get(HEADER_CONTENT_TYPE)).toBe(CONTENT_TYPE_TEXT);
    expect(await unreadable.text()).toBe("Upstream error 503");
  });

});
