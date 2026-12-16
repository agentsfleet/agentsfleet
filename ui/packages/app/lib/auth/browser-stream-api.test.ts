import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  directRawFetch,
  directVoidOrAction,
  registerBrowserTokenSource,
  reloadBrowserApiConfig,
} from "./browser-api";
import {
  beginBrowserAuthHydration,
  isBrowserAuthHydrating,
  waitForDirectTarget,
} from "./browser-token-source";

const fetchMock = vi.fn<(input: RequestInfo | URL, init?: RequestInit) => Promise<Response>>();

beforeEach(() => {
  vi.stubGlobal("fetch", fetchMock);
  vi.stubEnv("NEXT_PUBLIC_APP_URL", window.location.origin);
  reloadBrowserApiConfig();
});

afterEach(() => {
  registerBrowserTokenSource(null);
  fetchMock.mockReset();
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  reloadBrowserApiConfig();
});

describe("browser-api hydration, headers, and direct SSE streams", () => {
  it("awaits Clerk hydration, retries once on 401 with skipCache, and normalizes Headers/FormData", async () => {
    beginBrowserAuthHydration();
    const pending = directRawFetch("/v1/hydrated", { method: "GET" });

    const getToken = vi.fn(async (opts?: { skipCache?: boolean }) => (opts?.skipCache ? "jwt_fresh" : "jwt_stale"));
    fetchMock
      .mockResolvedValueOnce(new Response(JSON.stringify({ error_code: "UZ-AUTH-003" }), { status: 401 }))
      .mockResolvedValueOnce(new Response(JSON.stringify({ ok: true }), { status: 200 }));

    registerBrowserTokenSource(getToken);
    expect((await pending)?.status).toBe(200);
    expect(getToken.mock.calls).toEqual([[undefined], [{ skipCache: true }]]);
    expect(new Headers(fetchMock.mock.calls[1]?.[1]?.headers).get("authorization")).toBe("Bearer jwt_fresh");

    const custom = new Headers({ "If-Match": '"etag-1"' });
    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ ok: true }), { status: 200 }));
    await directRawFetch("/v1/headers", { method: "PATCH", headers: custom });
    expect(new Headers(fetchMock.mock.calls[2]?.[1]?.headers).get("if-match")).toBe('"etag-1"');

    const form = new FormData();
    form.append("file", "bytes");
    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ ok: true }), { status: 200 }));
    await directRawFetch("/v1/upload", { method: "POST", body: form });
    expect(new Headers(fetchMock.mock.calls[3]?.[1]?.headers).get("content-type")).toBeNull();
  });

  it("clears hydrating state after timeout and refuses looping when 401 refresh yields null", async () => {
    const getToken = vi.fn(async () => "jwt_1");
    registerBrowserTokenSource(getToken);
    beginBrowserAuthHydration();
    const target = await waitForDirectTarget(5);
    expect(await target?.getToken()).toBe("jwt_1");

    registerBrowserTokenSource(null);
    beginBrowserAuthHydration();
    const fallback = vi.fn().mockResolvedValue({ ok: true as const, data: "fb" });
    const hydratedAction = directVoidOrAction("/v1/hydrated-action", { method: "DELETE" }, fallback);
    registerBrowserTokenSource(null);
    expect(await hydratedAction).toEqual({ ok: true, data: undefined });
    expect(fallback).toHaveBeenCalledOnce();

    beginBrowserAuthHydration();
    expect(await waitForDirectTarget(5)).toBeNull();
    expect(isBrowserAuthHydrating()).toBe(false);

    const staleOnly = vi.fn(async (opts?: { skipCache?: boolean }) => (opts?.skipCache ? null : "jwt_stale"));
    registerBrowserTokenSource(staleOnly);
    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ detail: "expired" }), { status: 401 }));
    expect((await directRawFetch("/v1/no-refresh", { method: "GET" }))?.status).toBe(401);
  });

  it("opens direct SSE streams via directRawFetch with Accept header, no Content-Type, abort check, and one-shot 401 refresh", async () => {
    const controller = new AbortController();
    const streamInit = (signal: AbortSignal): RequestInit => ({
      method: "GET",
      cache: "no-store",
      signal,
      headers: { Accept: "text/event-stream" },
    });
    expect(await directRawFetch("/v1/workspaces/ws_1/fleets/f_1/turns/stream", streamInit(controller.signal))).toBeNull();

    const getToken = vi.fn(async (opts?: { skipCache?: boolean }) => (opts?.skipCache ? "jwt_2" : "jwt_1"));
    registerBrowserTokenSource(getToken);
    fetchMock
      .mockResolvedValueOnce(new Response(null, { status: 401 }))
      .mockResolvedValueOnce(new Response("event: heartbeat\ndata: {}\n\n", { status: 200 }));

    const res = await directRawFetch("/v1/workspaces/ws_1/fleets/f_1/turns/stream", streamInit(controller.signal));
    expect(res?.status).toBe(200);
    expect(getToken.mock.calls).toEqual([[undefined], [{ skipCache: true }]]);
    const retryCall = fetchMock.mock.calls[1];
    expect(typeof retryCall?.[0] === "string" ? retryCall[0] : "").toContain(
      "/v1/workspaces/ws_1/fleets/f_1/turns/stream",
    );
    const headers = new Headers(retryCall?.[1]?.headers);
    expect(headers.get("accept")).toBe("text/event-stream");
    expect(headers.get("authorization")).toBe("Bearer jwt_2");
    expect(headers.get("content-type")).toBeNull();
    expect(retryCall?.[1]?.signal).toBe(controller.signal);

    fetchMock.mockResolvedValueOnce(new Response(null, { status: 200 }));
    expect((await directRawFetch("/v1/stream-ok", streamInit(controller.signal)))?.status).toBe(200);
    registerBrowserTokenSource(async (opts) => (opts?.skipCache ? null : "jwt_1"));
    fetchMock.mockResolvedValueOnce(new Response(null, { status: 401 }));
    expect((await directRawFetch("/v1/stream-401", streamInit(controller.signal)))?.status).toBe(401);

    const aborted = new AbortController();
    aborted.abort();
    expect(await directRawFetch("/v1/aborted", streamInit(aborted.signal))).toBeNull();

    vi.stubEnv("NEXT_PUBLIC_API_URL", "");
    reloadBrowserApiConfig();
    expect(await directRawFetch("/v1/no-api", streamInit(controller.signal))).toBeNull();
  });
});
