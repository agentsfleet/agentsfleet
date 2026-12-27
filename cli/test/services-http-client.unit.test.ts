// HttpClient service tests — feed a custom fetchImpl through CliConfig
// + the live HttpClient layer and exercise every branch of toCliError
// (ApiError 5xx → ServerError, 4xx auth → ServerError with login hint,
// 4xx other → ServerError, fetch-failed → NetworkError, generic →
// NetworkError) plus a happy-path request.

import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { Cause, Effect, Exit, Layer, Option, Redacted } from "effect";
import { CliConfig } from "../src/services/config.ts";
import {
  HttpClient,
  httpClientLayer,
  resolveToken,
  type HttpRequestInput,
} from "../src/services/http-client.ts";

const configLayer = (apiUrl: string): Layer.Layer<CliConfig> =>
  Layer.succeed(CliConfig, {
    apiUrl,
    dashboardUrl: "https://dash.test.local",
    accessToken: Option.none(),
    jsonMode: false,
    telemetryPosthogKey: "phc_test",
    telemetryPosthogHost: "https://us.i.posthog.com",
  });

const SUITE_LAYER = (apiUrl: string): Layer.Layer<HttpClient> =>
  Layer.provide(httpClientLayer, configLayer(apiUrl));

const runRequest = <T = unknown>(input: HttpRequestInput) =>
  Effect.runPromise(
    Effect.provide(
      Effect.gen(function* () {
        const http = yield* HttpClient;
        return yield* http.request<T>(input);
      }),
      SUITE_LAYER("https://api.test.local"),
    ),
  );

const runRequestExit = (input: HttpRequestInput) =>
  Effect.runPromiseExit(
    Effect.provide(
      Effect.gen(function* () {
        const http = yield* HttpClient;
        return yield* http.request(input);
      }),
      SUITE_LAYER("https://api.test.local"),
    ),
  );

let originalFetch: typeof globalThis.fetch;

beforeEach(() => {
  originalFetch = globalThis.fetch;
});

afterEach(() => {
  globalThis.fetch = originalFetch;
});

const setFetch = (impl: typeof globalThis.fetch) => {
  globalThis.fetch = impl;
};

describe("HttpClient", () => {
  test("request succeeds when fetch returns 200", async () => {
    setFetch(
      (async () =>
        new Response(JSON.stringify({ ok: true }), {
          status: 200,
        })) as unknown as typeof globalThis.fetch,
    );
    const result = await runRequest<{ ok: boolean }>({ path: "/v1/x" });
    expect(result.ok).toBe(true);
  });

  test.each([
    {
      label: "ServerError with login hint when fetch returns 401",
      path: "/v1/x",
      fetchImpl: async () =>
        new Response(
          JSON.stringify({ error_code: "UZ-AUTH-002", detail: "unauthorized" }),
          { status: 401 },
        ),
      check: (fail: { _tag: string; message?: string }) => {
        expect(fail._tag).toBe("ServerError");
        expect(fail.message).toContain("re-authenticate");
        // A 401 is as likely a wrong target server as a bad credential — the
        // suggestion must name the API URL knobs, not only re-login.
        expect(fail.message).toContain("AGENTSFLEET_API_URL");
      },
    },
    {
      label: "ServerError carries 5xx hint",
      path: "/v1/x",
      fetchImpl: async () =>
        new Response(
          JSON.stringify({ error_code: "UZ-INTERNAL-001", detail: "db down" }),
          { status: 500 },
        ),
      check: (fail: { _tag: string; message?: string }) => {
        expect(fail._tag).toBe("ServerError");
        expect(fail.message).toContain("retry");
      },
    },
    {
      label: "ServerError preserves the draft refusal and request identity",
      path: "/v1/x",
      fetchImpl: async () =>
        new Response(
          JSON.stringify({
            error_code: "UZ-AGT-012",
            detail: "Review this draft before saving",
            request_id: "req_review",
          }),
          { status: 424 },
        ),
      check: (fail: unknown) => {
        expect(fail).toMatchObject({
          _tag: "ServerError",
          code: "UZ-AGT-012",
          requestId: "req_review",
          suggestion: "verify the request payload and retry",
        });
      },
    },
    {
      label: "workspace conflict suggests a distinct name",
      path: "/v1/workspaces",
      fetchImpl: async () =>
        new Response(
          JSON.stringify({
            error_code: "UZ-WORKSPACE-001",
            detail: "A workspace with this name already exists",
            request_id: "req_workspace",
          }),
          { status: 409 },
        ),
      check: (fail: { message?: string }) => {
        expect(fail).toMatchObject({
          _tag: "ServerError",
          code: "UZ-WORKSPACE-001",
          requestId: "req_workspace",
          suggestion:
            "run `agentsfleet workspace list`, then `agentsfleet workspace use <workspace_id>`, or choose another name",
        });
        expect(fail.message).not.toContain("retry");
      },
    },
    {
      label: "NetworkError when fetch throws fetch-failed",
      path: "/v1/x",
      fetchImpl: async () => {
        throw new TypeError("fetch failed");
      },
      check: (fail: { _tag: string }) => {
        expect(fail._tag).toBe("NetworkError");
      },
    },
    {
      label: "NetworkError (generic branch) when fetch throws a non-fetch-failed error",
      path: "/v1/x",
      fetchImpl: async () => {
        throw new Error("socket hang up");
      },
      check: (fail: { _tag: string; message?: string }) => {
        expect(fail._tag).toBe("NetworkError");
        expect(fail.message).toContain("socket hang up");
      },
    },
    {
      label: "NetworkError (generic branch) coerces a non-Error throw via String()",
      path: "/v1/x",
      fetchImpl: async () => {
        // oxlint-disable-next-line no-throw-literal -- fixture: non-Error throw exercises the String(cause) arm
        throw "plain-string-failure";
      },
      check: (fail: { _tag: string; message?: string }) => {
        expect(fail._tag).toBe("NetworkError");
        expect(fail.message).toContain("plain-string-failure");
      },
    },
  ])("$label", async ({ path, fetchImpl, check }) => {
    setFetch(fetchImpl as unknown as typeof globalThis.fetch);
    const exit = await runRequestExit({ path });
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      const fail = Option.getOrNull(Cause.findErrorOption(exit.cause));
      expect(fail).not.toBeNull();
      if (fail !== null) check(fail);
    }
  });

  test("buildHeaders includes Bearer when token provided", async () => {
    const captured: { auth?: string } = {};
    setFetch((async (_url: unknown, init: RequestInit | undefined) => {
      const headers = init?.headers;
      if (headers && typeof headers === "object" && !Array.isArray(headers)) {
        const auth = (headers as Record<string, string>)["Authorization"];
        if (auth !== undefined) captured.auth = auth;
      }
      return new Response("{}", { status: 200 });
    }) as unknown as typeof globalThis.fetch);
    await runRequest({
      path: "/v1/x",
      token: Redacted.make("secret-token-1"),
    });
    expect(captured.auth).toBe("Bearer secret-token-1");
  });

  test("request POST with body serializes object", async () => {
    const captured: { body?: string } = {};
    setFetch((async (_url: unknown, init: RequestInit | undefined) => {
      if (typeof init?.body === "string") captured.body = init.body;
      return new Response("{}", { status: 200 });
    }) as unknown as typeof globalThis.fetch);
    await runRequest({
      path: "/v1/y",
      method: "POST",
      body: { hello: "world" },
    });
    expect(captured.body).toContain('"hello"');
  });
});

describe("resolveToken helper", () => {
  // Env-first precedence: the env-sourced service API key (AGENTSFLEET_API_KEY)
  // wins over the stored login JWT.
  test("prefers env over stored", () => {
    const env = Option.some(Redacted.make("env-token"));
    const stored = Option.some(Redacted.make("stored-token"));
    const result = resolveToken(env, stored);
    expect(Option.isSome(result)).toBe(true);
    if (Option.isSome(result))
      expect(Redacted.value(result.value)).toBe("env-token");
  });
  test("falls back to stored when env is none", () => {
    const env = Option.none<Redacted.Redacted<string>>();
    const stored = Option.some(Redacted.make("stored-token"));
    const result = resolveToken(env, stored);
    expect(Option.isSome(result)).toBe(true);
    if (Option.isSome(result))
      expect(Redacted.value(result.value)).toBe("stored-token");
  });
  test("returns none when both unset", () => {
    const result = resolveToken(Option.none(), Option.none());
    expect(Option.isNone(result)).toBe(true);
  });
});

test("a connection that closes while files are sent says so, and never blames the network", async () => {
  const reset = Object.assign(new TypeError("The socket connection was closed unexpectedly"), { code: "ECONNRESET" });
  globalThis.fetch = (async () => { throw reset; }) as unknown as typeof globalThis.fetch;
  const failure = async (body: unknown) => {
    const exit = await runRequestExit({ path: "/v1/fleets", method: "POST", body });
    return Exit.isFailure(exit) ? Option.getOrThrow(Cause.findErrorOption(exit.cause)) : undefined;
  };
  expect(await failure(new FormData())).toMatchObject({
    _tag: "NetworkError",
    detail: "the connection closed while your files were being sent",
    suggestion: "check whether the message arrived before you send it again; a file may be larger than the server takes",
  });
  expect(await failure({ message: "hi" })).toMatchObject({ detail: "cannot reach agentsfleet API at https://api.test.local/v1/fleets" });
});

test("HttpClient auto-retries once on 429 UZ-API-001 for GET and non-empty operation_id POST and gives rate-limit suggestion", async () => {
  const limited = (retryAfter?: string) =>
    new Response(JSON.stringify({ error_code: "UZ-API-001", detail: "rate limited" }), {
      status: 429,
      headers: retryAfter === undefined ? {} : { "Retry-After": retryAfter },
    });
  let calls = 0;
  setFetch((async () => {
    calls += 1;
    if (calls === 1) return limited("0");
    if (calls === 2) return new Response(JSON.stringify({ ok: "get" }), { status: 200 });
    if (calls === 3) return limited("0.005");
    if (calls === 4) return new Response(JSON.stringify({ ok: "post" }), { status: 200 });
    return limited("0");
  }) as unknown as typeof globalThis.fetch);

  expect(await runRequest<{ ok: string }>({ path: "/v1/read" })).toEqual({ ok: "get" });
  expect(
    await runRequest<{ ok: string }>({
      path: "/v1/fleets",
      method: "POST",
      body: { operation_id: "0199a0b0-0000-7000-8000-000000000001" },
    }),
  ).toEqual({ ok: "post" });

  const plainPost = await runRequestExit({ path: "/v1/unsafe", method: "POST", body: { x: 1 } });
  expect(Exit.isFailure(plainPost)).toBe(true);
  if (Exit.isFailure(plainPost)) {
    const fail = Option.getOrThrow(Cause.findErrorOption(plainPost.cause));
    expect(fail).toMatchObject({
      _tag: "ServerError",
      status: 429,
      suggestion: "rate limit reached; wait briefly and retry",
    });
  }

  const blankOp = await runRequestExit({ path: "/v1/blank-op", method: "POST", body: { operation_id: "   " } });
  expect(Exit.isFailure(blankOp)).toBe(true);

  setFetch((async () => limited("3600")) as unknown as typeof globalThis.fetch);
  const tooLong = await runRequestExit({ path: "/v1/too-long" });
  expect(Exit.isFailure(tooLong)).toBe(true);

  const controller = new AbortController();
  setFetch((async () => limited("   ")) as unknown as typeof globalThis.fetch);
  const pending = runRequestExit({ path: "/v1/abort", signal: controller.signal });
  await new Promise((resolve) => setTimeout(resolve, 10));
  controller.abort(new Error("cancelled"));
  const aborted = await pending;
  expect(Exit.isFailure(aborted)).toBe(true);
});

test("HttpClient auto-retries once on transient 502/503/504 and FormData with operation_id", async () => {
  const transient = (status: number, retryAfter = "0") =>
    new Response(JSON.stringify({ error_code: "UZ-INTERNAL-001", detail: "gateway blip" }), {
      status,
      headers: { "Retry-After": retryAfter },
    });
  const opId = "0199a0b0-0000-7000-8000-000000000009";
  for (const status of [502, 503, 504] as const) {
    let calls = 0;
    setFetch((async () => {
      calls += 1;
      return calls === 1 ? transient(status) : new Response(JSON.stringify({ status }), { status: 200 });
    }) as unknown as typeof globalThis.fetch);
    const form = new FormData();
    form.append("request", new Blob([JSON.stringify({ message: "hi", operation_id: opId })], { type: "application/json" }));
    expect(await runRequest<{ status: number }>({ path: "/v1/messages", method: "POST", body: form })).toEqual({ status });
    expect(calls).toBe(2);
  }

  let strCalls = 0;
  setFetch((async () => {
    strCalls += 1;
    return strCalls === 1
      ? new Response(JSON.stringify({ error_code: "UZ-API-001", detail: "rate limited" }), {
          status: 429,
          headers: { "Retry-After": "0" },
        })
      : new Response(JSON.stringify({ ok: "form-str" }), { status: 200 });
  }) as unknown as typeof globalThis.fetch);
  const strForm = new FormData();
  strForm.append("request", JSON.stringify({ message: "hi", operation_id: opId }));
  expect(await runRequest<{ ok: string }>({ path: "/v1/messages", method: "POST", body: strForm })).toEqual({ ok: "form-str" });
  expect(strCalls).toBe(2);

  // Fallback delay without Retry-After header still retries once on transient 503.
  let noHeaderCalls = 0;
  setFetch((async () => {
    noHeaderCalls += 1;
    return noHeaderCalls === 1
      ? new Response(JSON.stringify({ error_code: "UZ-INTERNAL-001", detail: "restarting" }), { status: 503 })
      : new Response(JSON.stringify({ recovered: true }), { status: 200 });
  }) as unknown as typeof globalThis.fetch);
  expect(await runRequest<{ recovered: boolean }>({ path: "/v1/fleets" })).toEqual({ recovered: true });
  expect(noHeaderCalls).toBe(2);

  // FormData without a valid operation_id and 503 retry opt-out must NOT retry.
  for (const makeForm of [
    () => new FormData(),
    () => { const f = new FormData(); f.append("request", "{not-json"); return f; },
    () => { const f = new FormData(); f.append("request", JSON.stringify({ message: "no-op" })); return f; },
  ]) {
    let badFormCalls = 0;
    setFetch((async () => { badFormCalls += 1; return transient(503); }) as unknown as typeof globalThis.fetch);
    expect(Exit.isFailure(await runRequestExit({ path: "/v1/messages", method: "POST", body: makeForm() }))).toBe(true);
    expect(badFormCalls).toBe(1);
  }

  let optOutCalls = 0;
  setFetch((async () => {
    optOutCalls += 1;
    return new Response(JSON.stringify({ error: { retry_after_seconds: 0 } }), { status: 503 });
  }) as unknown as typeof globalThis.fetch);
  expect(Exit.isFailure(await runRequestExit({ path: "/v1/optout" }))).toBe(true);
  expect(optOutCalls).toBe(1);
});
