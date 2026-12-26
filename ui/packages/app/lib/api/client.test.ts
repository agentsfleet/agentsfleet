import { afterEach, describe, expect, it, vi } from "vitest";
import { parseRetryAfterHeaderValue, request, requireApiOrigin } from "./client";
import { readWorkspaceFetchAudit, resetWorkspaceFetchAudit, WORKSPACE_LIST_PATH } from "../acceptance/workspace-fetch-audit";
import { ApiError, RequestCancelledError } from "./errors";

const fetchMock = vi.fn();
vi.stubGlobal("fetch", fetchMock);

afterEach(() => {
  vi.unstubAllEnvs();
  resetWorkspaceFetchAudit();
  fetchMock.mockReset();
});

describe("parseRetryAfterHeaderValue", () => {
  it.each([
    ["numeric delta-seconds string", "3", 3000],
    ["non-numeric string", "abc", null],
    ["negative number string", "-5", null],
    ["missing header (null)", null, null],
  ] as const)("parses %s (%j) -> %j", (_label, input, expected) => {
    expect(parseRetryAfterHeaderValue(input)).toBe(expected);
  });
});

describe("requireApiOrigin", () => {
  it("returns the configured origin", () => {
    expect(requireApiOrigin()).toBe(process.env.NEXT_PUBLIC_API_URL);
  });

  it("throws when NEXT_PUBLIC_API_URL is unset instead of guessing a backend", () => {
    const prev = process.env.NEXT_PUBLIC_API_URL;
    delete process.env.NEXT_PUBLIC_API_URL;
    try {
      expect(() => requireApiOrigin()).toThrow(/NEXT_PUBLIC_API_URL is unset/);
    } finally {
      process.env.NEXT_PUBLIC_API_URL = prev;
    }
  });
});

describe("BASE origin selection", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.resetModules();
    vi.stubGlobal("fetch", fetchMock); // restore the suite-wide fetch stub
  });

  it("routes through the same-origin /backend proxy in the browser", async () => {
    const mod = await import("./client");
    expect(mod.BASE).toBe("/backend"); // happy-dom defines window
  });

  it("targets the absolute API origin on the server (window undefined) and runs inside a server span", async () => {
    vi.resetModules();
    vi.stubGlobal("window", undefined);
    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ ok: true }), { status: 200 }));
    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ ok: true }), { status: 200 }));
    const mod = await import("./client");
    expect(mod.BASE).toBe(mod.API_ORIGIN);
    expect(mod.BASE).not.toBe("/backend");
    await mod.request("/v1/models?limit=10", {}, "tok");
    await mod.request("/v1/models", {}, "tok");
    expect(sentTraceparent(0)).toMatch(/^00-[0-9a-f]{32}-[0-9a-f]{16}-01$/);
    expect(sentTraceparent(1)).toMatch(/^00-[0-9a-f]{32}-[0-9a-f]{16}-01$/);
  });
});

describe("request", () => {
  it("sets bearer auth and Content-Type on every call", async () => {
    fetchMock.mockResolvedValue({ ok: true, status: 200, json: async () => ({ ok: true }) });
    await request("/v1/test", { method: "GET" }, "tok_abc");
    expect(fetchMock).toHaveBeenCalledWith(
      expect.stringContaining("/v1/test"),
      expect.objectContaining({
        headers: expect.objectContaining({
          Authorization: "Bearer tok_abc",
          "Content-Type": "application/json",
        }),
      }),
    );
  });

  it("returns undefined for 204 No Content without parsing body", async () => {
    const jsonFn = vi.fn();
    fetchMock.mockResolvedValue({ ok: true, status: 204, json: jsonFn });
    const result = await request("/v1/test", { method: "DELETE" }, "tok");
    expect(result).toBeUndefined();
    expect(jsonFn).not.toHaveBeenCalled();
  });

  it("audits only GET workspace list requests", async () => {
    vi.stubEnv("AGENTSFLEET_E2E_AUDIT", "1");
    fetchMock.mockResolvedValue({ ok: true, status: 200, json: async () => ({ ok: true }) });

    await request(WORKSPACE_LIST_PATH, { method: "GET" }, "tok");
    await request(WORKSPACE_LIST_PATH, { method: "POST" }, "tok");

    expect(readWorkspaceFetchAudit()).toEqual({
      total: 1,
      byPath: { [WORKSPACE_LIST_PATH]: 1 },
    });
  });

  it.each([
    {
      label: "maps full RFC 7807 body (detail, error_code, request_id)",
      method: "DELETE",
      response: {
        ok: false,
        status: 409,
        json: async () => ({
          docs_uri: "https://docs.agentsfleet.net/error-codes#UZ-AGT-020",
          title: "Fleet archived",
          detail: "fleet is archived",
          error_code: "UZ-AGT-020",
          request_id: "req_1",
        }),
      },
      expected: { status: 409, code: "UZ-AGT-020", message: "fleet is archived", requestId: "req_1" },
    },
    {
      label: "prefers user_message over detail when curated override is present",
      method: "PUT",
      response: {
        ok: false,
        status: 400,
        json: async () => ({
          detail: "The effective model is not present in model.platform_models.",
          error_code: "UZ-PROVIDER-004",
          user_message: "That model isn't in our catalogue yet. Pick a listed model, or ask us to add support for it.",
        }),
      },
      expected: {
        status: 400,
        code: "UZ-PROVIDER-004",
        message: "That model isn't in our catalogue yet. Pick a listed model, or ask us to add support for it.",
      },
    },
    {
      label: "falls back to title when error body omits detail",
      method: "GET",
      response: {
        ok: false,
        status: 403,
        json: async () => ({ title: "Operator access required", error_code: "UZ-AUTH-001" }),
      },
      expected: { status: 403, code: "UZ-AUTH-001", message: "Operator access required" },
    },
    {
      label: "falls back to UZ-UNKNOWN when error_code is absent",
      method: "GET",
      response: {
        ok: false,
        status: 500,
        json: async () => ({ detail: "internal error" }),
      },
      expected: { status: 500, code: "UZ-UNKNOWN", message: "internal error" },
    },
    {
      label: "falls back to statusText when a non-JSON body throws SyntaxError",
      method: "GET",
      response: {
        ok: false,
        status: 500,
        statusText: "Server Error",
        // What `Response.json()` throws for a non-JSON body (e.g. proxy HTML 502).
        json: async () => {
          throw new SyntaxError("bad json");
        },
      },
      expected: { status: 500, code: "UZ-UNKNOWN", message: "Server Error" },
    },
  ])("RFC 7807 error mapping: $label", async ({ method, response, expected }) => {
    fetchMock.mockResolvedValue(response);
    const err = (await request("/v1/test", { method }, "tok").catch((e) => e)) as ApiError;
    expect(err).toBeInstanceOf(ApiError);
    expect(err).toMatchObject(expected);
  });
});

/** The traceparent sent on the nth fetch, asserting the call actually happened. */
function sentTraceparent(callIndex: number): string {
  const call = fetchMock.mock.calls[callIndex];
  expect(call, `expected a fetch call at index ${callIndex}`).toBeDefined();
  const init = call?.[1] as RequestInit | undefined;
  const headers = init?.headers as Record<string, string> | undefined;
  expect(headers, "fetch was called without headers").toBeDefined();
  return headers?.traceparent as string;
}

describe("test_library_next_cancel_case — a navigation abort", () => {
  it("surfaces as RequestCancelledError naming the path, not an unhandled DOMException", async () => {
    // What `fetch` does when an AbortSignal fires mid-flight.
    const abortError = new Error("The operation was aborted.");
    abortError.name = "AbortError";
    fetchMock.mockRejectedValue(abortError);

    const controller = new AbortController();
    controller.abort();

    const err = await request("/v1/tenants/me/models", { signal: controller.signal }, "tok").catch((e) => e);
    expect(err).toBeInstanceOf(RequestCancelledError);
    expect((err as Error).message).toContain("/v1/tenants/me/models");
  });

  it("leaves a real transport failure alone", async () => {
    // Only an abort is reclassified. A genuine network error must keep
    // propagating, or a dead backend reads to the caller as a user action.
    const networkError = new Error("network down");
    fetchMock.mockRejectedValue(networkError);

    await expect(request("/v1/models", {}, "tok")).rejects.toBe(networkError);
  });
});

describe("a body that fails to read", () => {
  it("surfaces a failure that is neither a broken stream nor bad JSON, unretried", async () => {
    // Not an abort, not a timeout, not the SyntaxError a non-JSON body throws:
    // the reader has nothing to say about it, so the caller gets the error it
    // was, and the policy — which reads it as fatal — makes no second attempt.
    const readFailure = new Error("body stream closed early");
    fetchMock.mockResolvedValue({
      ok: true,
      status: 200,
      statusText: "OK",
      headers: new Headers(),
      json: async () => {
        throw readFailure;
      },
    });

    await expect(request("/v1/models", {}, "tok")).rejects.toBe(readFailure);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });
});

describe("test_library_trace_and_stage_schema — traceparent propagation", () => {
  it("sends a well-formed W3C traceparent the server will accept", async () => {
    const spy = fetchMock;
    spy.mockResolvedValue(new Response(JSON.stringify({ ok: true }), { status: 200 }));

    await request("/v1/models", {}, "tok");

    const sent = sentTraceparent(0);
    // `00-<32 hex>-<16 hex>-01`, the exact W3C `traceparent` shape. A Trace
    // Context reader ignores a value it cannot parse, which costs correlation
    // silently — so the shape is asserted rather than merely present.
    expect(sent).toMatch(/^00-[0-9a-f]{32}-[0-9a-f]{16}-01$/);
  });

  it("mints a fresh trace per request rather than reusing one", async () => {
    const spy = fetchMock;
    // One Response per call, as fetch returns: a body reads once, and the
    // transport reads every body it is handed.
    spy.mockImplementation(async () => new Response(JSON.stringify({ ok: true }), { status: 200 }));

    await request("/v1/models", {}, "tok");
    await request("/v1/models", {}, "tok");

    const first = sentTraceparent(0);
    const second = sentTraceparent(1);
    // Two page loads sharing one trace id would collapse every request in a
    // session into a single unreadable trace.
    expect(first).not.toBe(second);
  });

  it("preserves caller headers across record, Headers, and tuple formats without numeric keys and links server child spans", async () => {
    const spy = fetchMock;
    spy.mockImplementation(async () => new Response(JSON.stringify({ ok: true }), { status: 200 }));

    const explicit = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
    await request("/v1/models", { headers: { traceparent: explicit, "If-Match": '"etag-1"' } }, "tok");
    await request("/v1/models", { headers: new Headers({ traceparent: explicit, "If-Match": '"etag-2"', "Content-Type": "text/plain" }) }, "tok");
    await request("/v1/models", { headers: [["traceparent", explicit], ["If-Match", '"etag-3"']] }, "tok");
    await request("/v1/models", { headers: { "X-Other": "1", Authorization: "Bearer spoof" } }, "tok");

    expect(sentTraceparent(0)).toBe(explicit);
    expect(sentTraceparent(1)).toBe(explicit);
    expect(sentTraceparent(2)).toBe(explicit);
    expect(sentTraceparent(3)).toMatch(/^00-[0-9a-f]{32}-[0-9a-f]{16}-01$/);
    const h0 = fetchMock.mock.calls[0]?.[1]?.headers as Record<string, string>;
    const h1 = fetchMock.mock.calls[1]?.[1]?.headers as Record<string, string>;
    const h2 = fetchMock.mock.calls[2]?.[1]?.headers as Record<string, string>;
    const h3 = fetchMock.mock.calls[3]?.[1]?.headers as Record<string, string>;
    expect(h0["If-Match"]).toBe('"etag-1"');
    expect(h1["if-match"] ?? h1["If-Match"]).toBe('"etag-2"');
    expect(h1["content-type"] ?? h1["Content-Type"]).toBe("text/plain");
    expect(h2["If-Match"]).toBe('"etag-3"');
    expect(h2["0"]).toBeUndefined();
    expect(h3["X-Other"]).toBe("1");
    expect(h3.Authorization).toBe("Bearer tok");

    // Server-side (`window === undefined`): `afd.http.request` creates a child span
    // sharing the parent's `traceId` with a fresh child `spanId` (never overwritten by parent).
    const savedWindow = globalThis.window;
    Object.defineProperty(globalThis, "window", { value: undefined, configurable: true });
    try {
      await request("/v1/models", { headers: { traceparent: explicit, "If-Match": '"srv"' } }, "tok");
      const childTp = sentTraceparent(4);
      expect(childTp).toMatch(/^00-4bf92f3577b34da6a3ce929d0e0e4736-[0-9a-f]{16}-01$/);
      expect(childTp).not.toBe(explicit);
      const h4 = fetchMock.mock.calls[4]?.[1]?.headers as Record<string, string>;
      expect(h4["If-Match"]).toBe('"srv"');
    } finally {
      Object.defineProperty(globalThis, "window", { value: savedWindow, configurable: true });
    }
  });

  it("templatizes concrete UUIDs and resource names before exporting OTLP http.route attributes", async () => {
    const { templatizeApiRoute } = await import("./client");
    expect(
      templatizeApiRoute("/v1/workspaces/01900000-0000-7000-8000-00000000beef/secrets/stripe-live-key?raw=1"),
    ).toBe("/v1/workspaces/{id}/secrets/{param}");
    expect(
      templatizeApiRoute("/v1/workspaces/ws_1/fleets/fl_2/memories/secret-mem-key"),
    ).toBe("/v1/workspaces/{param}/fleets/{param}/memories/{param}");
    expect(
      templatizeApiRoute("/v1/tenants/me/apps/jira/connect"),
    ).toBe("/v1/tenants/me/apps/{param}/connect");
    expect(
      templatizeApiRoute("/v1/tenants/me/apps/github/repositories/acme-private/secret-repo/branches"),
    ).toBe("/v1/tenants/me/apps/{param}/repositories/{param}/{param}/branches");
    expect(
      templatizeApiRoute("/v1/workspaces/ws_1/fleets/fl_2/repositories/01900000-0000-7000-8000-00000000beef"),
    ).toBe("/v1/workspaces/{param}/fleets/{param}/repositories/{id}");
    expect(templatizeApiRoute("/v1/models/default")).toBe("/v1/models/default");
  });

  it("retries once after Retry-After on 429 UZ-API-001 for GET and non-empty operation_id POST, never for plain or blank operation_id POST", async () => {
    const limited = (retryAfter?: string) =>
      new Response(JSON.stringify({ error_code: "UZ-API-001", user_message: "Too many requests." }), {
        status: 429,
        headers: retryAfter === undefined ? {} : { "Retry-After": retryAfter },
      });
    fetchMock
      .mockResolvedValueOnce(limited("0"))
      .mockResolvedValueOnce(new Response(JSON.stringify({ ok: "get" }), { status: 200 }))
      .mockResolvedValueOnce(limited("0.005"))
      .mockResolvedValueOnce(new Response(JSON.stringify({ ok: "post" }), { status: 200 }))
      .mockResolvedValueOnce(limited("0"))
      .mockResolvedValueOnce(limited("0"))
      .mockResolvedValueOnce(limited("0"))
      .mockResolvedValueOnce(limited("3600"));

    await expect(request("/v1/read", { method: "GET" }, "tok")).resolves.toEqual({ ok: "get" });
    await expect(
      request("/v1/fleets", { method: "POST", body: JSON.stringify({ operation_id: "0199a0b0-0000-7000-8000-000000000001" }) }, "tok"),
    ).resolves.toEqual({ ok: "post" });
    await expect(request("/v1/unsafe", { method: "POST", body: "not-json" }, "tok")).rejects.toMatchObject({ status: 429, code: "UZ-API-001" });
    await expect(request("/v1/unsafe-obj", { method: "POST", body: new FormData() }, "tok")).rejects.toMatchObject({ status: 429, code: "UZ-API-001" });
    await expect(request("/v1/blank-op", { method: "POST", body: JSON.stringify({ operation_id: "   " }) }, "tok")).rejects.toMatchObject({ status: 429, code: "UZ-API-001" });
    await expect(request("/v1/too-long", { method: "GET" }, "tok")).rejects.toMatchObject({ status: 429, code: "UZ-API-001" });

    const owner = new AbortController();
    fetchMock.mockResolvedValueOnce(limited("   "));
    const waiting = request("/v1/abort", { method: "GET", signal: owner.signal }, "tok");
    await new Promise((resolve) => setTimeout(resolve, 10));
    owner.abort("user-cancelled");
    await expect(waiting).rejects.toBeInstanceOf(RequestCancelledError);

    const overflowOwner = new AbortController();
    fetchMock.mockResolvedValueOnce(limited("9".repeat(400)));
    const overflowWaiting = request("/v1/overflow", { method: "GET", signal: overflowOwner.signal }, "tok");
    await new Promise((resolve) => setTimeout(resolve, 10));
    overflowOwner.abort("overflow-cancelled");
    await expect(overflowWaiting).rejects.toBeInstanceOf(RequestCancelledError);

    const zeroOwner = new AbortController();
    fetchMock.mockImplementationOnce(async () => {
      const res = limited("0");
      zeroOwner.abort("custom-reason");
      return res;
    });
    await expect(request("/v1/zero-abort", { method: "GET", signal: zeroOwner.signal }, "tok")).rejects.toBeInstanceOf(RequestCancelledError);
  });
});
