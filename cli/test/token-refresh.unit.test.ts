import { describe, expect, test } from "bun:test";
import { Cause, Effect, Exit, Layer, Option, Redacted } from "effect";

import { extractOAuthTokens } from "../src/commands/auth/login-oauth.ts";
import {
  refreshIdToken,
  revokeRefreshToken,
} from "../src/commands/auth/login-oauth-refresh.ts";
import {
  needsTokenRefresh,
  refreshStoredTokenIfNeeded,
} from "../src/commands/auth/token-refresh.ts";
import { AuthError } from "../src/errors/index.ts";
import type { FetchImpl } from "../src/lib/http.ts";
import { validateRequiredApiKeyId } from "../src/lib/id.ts";
import { CliConfig, type CliConfigShape } from "../src/services/config.ts";
import {
  Credentials,
  type CredentialsSnapshot,
  type SaveAccessTokenInput,
} from "../src/services/credentials.ts";

const ISSUER = "https://clerk.example.test";
const CLIENT_ID = "cli_client_1";
const API_URL = "https://api.example.test";
const makeJwt = (payload: Record<string, unknown>, sig: string): string =>
  [
    Buffer.from(JSON.stringify({ alg: "RS256" })).toString("base64url"),
    Buffer.from(JSON.stringify(payload)).toString("base64url"),
    sig,
  ].join(".");

const CURRENT_JWT = makeJwt({ sub: "user_1", exp: 10 }, "sig_old");
const REFRESHED_JWT = makeJwt({ sub: "user_1", exp: 4_000_000_000 }, "sig_new");
const NO_EXP_JWT = makeJwt({ sub: "user_1" }, "sig_no_exp");
const OLD_REFRESH = "rt_old_refresh";
const NEW_REFRESH = "rt_rotated_refresh";

const jsonFetch = (
  status: number,
  body: Record<string, unknown>,
  capture?: (url: string, bodyText: string, init?: RequestInit) => void,
): FetchImpl =>
  async (input, init) => {
    capture?.(String(input), typeof init?.body === "string" ? init.body : "", init);
    return new Response(JSON.stringify(body), {
      status,
      headers: { "content-type": "application/json" },
    });
  };

const makeSnapshot = (overrides: Partial<CredentialsSnapshot> = {}): CredentialsSnapshot => ({
  accessToken: Option.some(Redacted.make(CURRENT_JWT)),
  refreshToken: Option.some(Redacted.make(OLD_REFRESH)),
  expiresAt: Date.now() - 10_000,
  issuer: ISSUER,
  clientId: CLIENT_ID,
  savedAt: Date.now() - 120_000,
  apiUrl: API_URL,
  ...overrides,
});

const makeConfigLayer = (fetchImpl: FetchImpl): Layer.Layer<CliConfig> =>
  Layer.succeed(CliConfig, {
    apiUrl: API_URL,
    dashboardUrl: "https://app.example.test",
    accessToken: Option.none(),
    jsonMode: false,
    telemetryPosthogKey: "",
    telemetryPosthogHost: API_URL,
    fetchImpl,
  } satisfies CliConfigShape);

describe("extractOAuthTokens and OIDC token refresh", () => {
  test("extractOAuthTokens uses expires_in when id_token carries no exp claim", () => {
    const before = Date.now();
    const tokens = extractOAuthTokens(200, {
      id_token: NO_EXP_JWT,
      expires_in: 120,
    });
    const after = Date.now();
    expect(tokens?.idToken).toBe(NO_EXP_JWT);
    expect(tokens?.refreshToken).toBeNull();
    expect(tokens?.expiresAt).not.toBeNull();
    expect(tokens!.expiresAt!).toBeGreaterThanOrEqual(before + 120_000);
    expect(tokens!.expiresAt!).toBeLessThanOrEqual(after + 120_000);
  });

  test("refreshIdToken posts refresh_token grant with redirect:error and decodes rotated tokens", async () => {
    let seenUrl = "";
    let seenBody = "";
    let seenRedirect: string | undefined;
    const fetchFn = jsonFetch(
      200,
      { id_token: REFRESHED_JWT, refresh_token: NEW_REFRESH },
      (url, bodyText, init) => {
        seenUrl = url;
        seenBody = bodyText;
        seenRedirect = init?.redirect;
      },
    );
    const refreshed = await Effect.runPromise(
      refreshIdToken(fetchFn, {
        issuer: `${ISSUER}/`,
        clientId: CLIENT_ID,
        refreshToken: OLD_REFRESH,
      }),
    );
    expect(seenUrl).toBe(`${ISSUER}/oauth/token`);
    expect(seenRedirect).toBe("error");
    expect(seenBody).toContain("grant_type=refresh_token");
    expect(seenBody).toContain(`client_id=${CLIENT_ID}`);
    expect(seenBody).toContain(`refresh_token=${OLD_REFRESH}`);
    expect(refreshed.idToken).toBe(REFRESHED_JWT);
    expect(refreshed.refreshToken).toBe(NEW_REFRESH);
    expect(refreshed.expiresAt).toBe(4_000_000_000_000);
  });

  test("refreshIdToken and revokeRefreshToken reject unsafe issuer URLs without dialing", async () => {
    let called = 0;
    const failFetch: FetchImpl = async () => {
      called += 1;
      return new Response("{}", { status: 200 });
    };
    const refreshExit = await Effect.runPromiseExit(
      refreshIdToken(failFetch, {
        issuer: "http://evil.example.test",
        clientId: CLIENT_ID,
        refreshToken: OLD_REFRESH,
      }),
    );
    expect(Exit.isFailure(refreshExit)).toBe(true);
    const unsafeErr = Exit.isFailure(refreshExit)
      ? Option.getOrNull(Cause.findErrorOption(refreshExit.cause))
      : null;
    expect(unsafeErr).toBeInstanceOf(AuthError);
    expect((unsafeErr as AuthError).code).toBe("UZ-AUTH-025");
    expect((unsafeErr as AuthError).detail).toContain("unsafe");
    const revokeErr = await Effect.runPromise(
      revokeRefreshToken(failFetch, {
        issuer: "http://evil.example.test",
        clientId: CLIENT_ID,
        refreshToken: OLD_REFRESH,
      }),
    );
    expect(revokeErr).toContain("unsafe");
    expect(called).toBe(0);
  });

  test("refreshIdToken fails with AuthError on HTTP error or network throw", async () => {
    let permanentCalls = 0;
    const httpExit = await Effect.runPromiseExit(
      refreshIdToken(
        async () => {
          permanentCalls += 1;
          return new Response(
            JSON.stringify({ error: "invalid_grant", error_description: "refresh token revoked" }),
            { status: 400, headers: { "content-type": "application/json" } },
          );
        },
        { issuer: ISSUER, clientId: CLIENT_ID, refreshToken: OLD_REFRESH },
      ),
    );
    expect(permanentCalls).toBe(1);
    expect(Exit.isFailure(httpExit)).toBe(true);
    const httpErr = Exit.isFailure(httpExit) ? Option.getOrNull(Cause.findErrorOption(httpExit.cause)) : null;
    expect(httpErr).toBeInstanceOf(AuthError);
    expect((httpErr as AuthError).detail).toContain("refresh token revoked");

    let netCalls = 0;
    const errExit = await Effect.runPromiseExit(
      refreshIdToken(
        async () => {
          netCalls += 1;
          throw new Error("socket closed");
        },
        { issuer: ISSUER, clientId: CLIENT_ID, refreshToken: OLD_REFRESH },
      ),
    );
    expect(netCalls).toBe(2);
    const netErr = Exit.isFailure(errExit) ? Option.getOrNull(Cause.findErrorOption(errExit.cause)) : null;
    expect(netErr).toBeInstanceOf(AuthError);
    expect((netErr as AuthError).detail).toContain("socket closed");

    const strExit = await Effect.runPromiseExit(
      refreshIdToken(() => Promise.reject("offline"), { issuer: ISSUER, clientId: CLIENT_ID, refreshToken: OLD_REFRESH }),
    );
    const strErr = Exit.isFailure(strExit) ? Option.getOrNull(Cause.findErrorOption(strExit.cause)) : null;
    expect(strErr).toBeInstanceOf(AuthError);
    expect((strErr as AuthError).detail).toContain("offline");
  });

  test.each([
    { label: "network error", fail: () => Promise.reject(new Error("ECONNRESET")) },
    { label: "HTTP 502", fail: async () => new Response("bad gateway", { status: 502 }) },
    { label: "HTTP 503", fail: async () => new Response("unavailable", { status: 503 }) },
    { label: "HTTP 429", fail: async () => new Response("rate limited", { status: 429 }) },
  ])("refreshIdToken retries once and recovers after a transient $label blip", async ({ fail }) => {
    let calls = 0;
    const refreshed = await Effect.runPromise(
      refreshIdToken(
        async () => {
          calls += 1;
          if (calls === 1) return fail();
          return new Response(
            JSON.stringify({ id_token: REFRESHED_JWT, refresh_token: NEW_REFRESH }),
            { status: 200, headers: { "content-type": "application/json" } },
          );
        },
        { issuer: ISSUER, clientId: CLIENT_ID, refreshToken: OLD_REFRESH },
      ),
    );
    expect(calls).toBe(2);
    expect(refreshed.idToken).toBe(REFRESHED_JWT);
    expect(refreshed.refreshToken).toBe(NEW_REFRESH);
  });

  test("revokeRefreshToken handles 200, HTTP failure, and network error", async () => {
    expect(
      await Effect.runPromise(
        revokeRefreshToken(jsonFetch(200, {}), {
          issuer: ISSUER,
          clientId: CLIENT_ID,
          refreshToken: OLD_REFRESH,
        }),
      ),
    ).toBeNull();
    expect(
      await Effect.runPromise(
        revokeRefreshToken(jsonFetch(500, {}), {
          issuer: ISSUER,
          clientId: CLIENT_ID,
          refreshToken: OLD_REFRESH,
        }),
      ),
    ).toContain("HTTP 500");
    expect(
      await Effect.runPromise(
        revokeRefreshToken(
          () => Promise.reject("reset"),
          { issuer: ISSUER, clientId: CLIENT_ID, refreshToken: OLD_REFRESH },
        ),
      ),
    ).toBe("reset");
  });
});

describe("needsTokenRefresh and refreshStoredTokenIfNeeded", () => {
  test("needsTokenRefresh checks expiry window, refresh token, issuer, and clientId", () => {
    const now = 1_000_000;
    expect(needsTokenRefresh(makeSnapshot({ expiresAt: null }), now)).toBe(false);
    expect(needsTokenRefresh(makeSnapshot({ expiresAt: now + 300_000 }), now)).toBe(false);
    expect(needsTokenRefresh(makeSnapshot({ expiresAt: now + 30_000 }), now)).toBe(true);
    expect(needsTokenRefresh(makeSnapshot({ expiresAt: now + 30_000, refreshToken: Option.none() }), now)).toBe(false);
    expect(needsTokenRefresh(makeSnapshot({ expiresAt: now + 30_000, issuer: null }), now)).toBe(false);
    expect(needsTokenRefresh(makeSnapshot({ expiresAt: now + 30_000, clientId: null }), now)).toBe(false);
  });

  test("refreshStoredTokenIfNeeded saves rotated refresh token and preserves prior refresh token when omitted", async () => {
    const saved: SaveAccessTokenInput[] = [];
    const credsLayer = Layer.succeed(Credentials, {
      getAccessToken: Effect.succeed(Option.some(Redacted.make(CURRENT_JWT))),
      snapshot: Effect.succeed(makeSnapshot()),
      saveAccessToken: (input) => Effect.sync(() => { saved.push(input); }),
      clearAccessToken: Effect.void,
    });

    const rotated = await Effect.runPromise(
      refreshStoredTokenIfNeeded(makeSnapshot(), Redacted.make(CURRENT_JWT)).pipe(
        Effect.provide(
          Layer.merge(
            makeConfigLayer(jsonFetch(200, { id_token: REFRESHED_JWT, refresh_token: NEW_REFRESH })),
            credsLayer,
          ),
        ),
      ),
    );
    expect(Redacted.value(rotated)).toBe(REFRESHED_JWT);
    expect(Redacted.value(saved[0]!.refreshToken!)).toBe(NEW_REFRESH);

    const kept = await Effect.runPromise(
      refreshStoredTokenIfNeeded(makeSnapshot({ apiUrl: null }), Redacted.make(CURRENT_JWT)).pipe(
        Effect.provide(
          Layer.merge(
            makeConfigLayer(jsonFetch(200, { id_token: REFRESHED_JWT })),
            Layer.succeed(Credentials, {
              getAccessToken: Effect.succeed(Option.some(Redacted.make(CURRENT_JWT))),
              snapshot: Effect.succeed(makeSnapshot({ apiUrl: null })),
              saveAccessToken: (input) => Effect.sync(() => { saved.push(input); }),
              clearAccessToken: Effect.void,
            }),
          ),
        ),
      ),
    );
    expect(Redacted.value(kept)).toBe(REFRESHED_JWT);
    expect(Redacted.value(saved[1]!.refreshToken!)).toBe(OLD_REFRESH);
    expect(saved[1]!.apiUrl).toBeUndefined();
  });

  test("refreshStoredTokenIfNeeded acquires lock and reuses fresh token written by sibling process", async () => {
    let fetchCalls = 0;
    let locked = 0;
    const freshSnap = makeSnapshot({
      accessToken: Option.some(Redacted.make(REFRESHED_JWT)),
      expiresAt: Date.now() + 600_000,
    });
    const credsLayer = Layer.succeed(Credentials, {
      getAccessToken: Effect.succeed(Option.some(Redacted.make(REFRESHED_JWT))),
      snapshot: Effect.succeed(freshSnap),
      saveAccessToken: () => Effect.void,
      clearAccessToken: Effect.void,
      withRefreshLock: (eff) =>
        Effect.sync(() => { locked += 1; }).pipe(Effect.andThen(eff)),
    });
    const result = await Effect.runPromise(
      refreshStoredTokenIfNeeded(makeSnapshot(), Redacted.make(CURRENT_JWT)).pipe(
        Effect.provide(
          Layer.merge(
            makeConfigLayer(async () => {
              fetchCalls += 1;
              return new Response("{}", { status: 200 });
            }),
            credsLayer,
          ),
        ),
      ),
    );
    expect(locked).toBe(1);
    expect(fetchCalls).toBe(0);
    expect(Redacted.value(result)).toBe(REFRESHED_JWT);
  });

  test("refreshStoredTokenIfNeeded fails closed if concurrent logout cleared session", async () => {
    let fetchCalls = 0;
    const clearedSnap = makeSnapshot({
      accessToken: Option.none(),
      refreshToken: Option.none(),
      expiresAt: null,
    });
    const credsLayer = Layer.succeed(Credentials, {
      getAccessToken: Effect.succeed(Option.none()),
      snapshot: Effect.succeed(clearedSnap),
      saveAccessToken: () => Effect.void,
      clearAccessToken: Effect.void,
      withRefreshLock: (eff) => eff,
    });
    const exit = await Effect.runPromiseExit(
      refreshStoredTokenIfNeeded(makeSnapshot(), Redacted.make(CURRENT_JWT)).pipe(
        Effect.provide(
          Layer.merge(
            makeConfigLayer(async () => {
              fetchCalls += 1;
              return new Response("{}", { status: 200 });
            }),
            credsLayer,
          ),
        ),
      ),
    );
    expect(fetchCalls).toBe(0);
    const err = Exit.isFailure(exit) ? Option.getOrNull(Cause.findErrorOption(exit.cause)) : null;
    expect(err).toBeInstanceOf(AuthError);
    expect((err as AuthError).detail).toContain("cleared");
  });
});

describe("validateRequiredApiKeyId", () => {
  test("rejects missing and blank values as required", () => {
    expect(validateRequiredApiKeyId("", "api_key_id")).toEqual({
      ok: false,
      message: "api_key_id is required",
    });
    expect(validateRequiredApiKeyId("   ", "api_key_id")).toEqual({
      ok: false,
      message: "api_key_id is required",
    });
    expect(validateRequiredApiKeyId(undefined, "api_key_id")).toEqual({
      ok: false,
      message: "api_key_id is required",
    });
  });

  test("checks the characters and leaves the length to the server", () => {
    expect(validateRequiredApiKeyId("a".repeat(129), "api_key_id")).toEqual({ ok: true });
    expect(validateRequiredApiKeyId("ak/1", "api_key_id")).toEqual({
      ok: false,
      message: "invalid api_key_id: expected an API key ID (letters, digits, - or _)",
    });
  });
});
