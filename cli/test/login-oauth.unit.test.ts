// Standard OAuth 2.0 PKCE (`S256`) loopback + RFC 8628 Device Grant login tests.
// RFC 8628 Device Authorization Grant pointing at `<app_url>/oauth/device`.

import type { CliOAuthConfig } from "../src/commands/auth/login-oauth.ts";
import type { FetchImpl } from "../src/lib/http.ts";
import type { HttpRequestInput } from "../src/services/http-client.ts";

import { describe, expect, test } from "bun:test";
import { Cause, Effect, Exit, Layer, Option, Redacted } from "effect";
import { loginEffect } from "../src/commands/auth/login.ts";
import { LoginCallback, CALLBACK_STATUS } from "../src/commands/auth/login-callback.ts";
import {
  buildAuthorizeUrl,
  exchangeAuthCode,
  generatePkcePair,
  pkceChallenge,
} from "../src/commands/auth/login-oauth.ts";
import {
  deviceVerificationUrl,
  pollDeviceToken,
} from "../src/commands/auth/login-oauth-device.ts";
import { AUTH_CLI_CONFIG_PATH, USERS_ME_PATH } from "../src/lib/api-paths.ts";
import { AuthError, SessionAbortedError } from "../src/errors/index.ts";
import { Browser } from "../src/services/browser.service.ts";
import { Credentials } from "../src/services/credentials.ts";
import { HttpClient } from "../src/services/http-client.ts";
import { OUTPUT_FORMAT, Output } from "../src/services/output.ts";
import { outputDouble } from "./helpers-output-double.ts";
import {
  analyticsLayer,
  inputAlwaysEmpty,
  makeConfig,
  makeRec,
  outputLayer,
  stdinTty,
  telemetryLayer,
  workspacesLayer,
} from "./helpers-login-effect.ts";
import { IDENTITY, TEST_JWT, TEST_REFRESH_TOKEN } from "./login-acceptance-fixtures.ts";

const CFG: CliOAuthConfig = {
  issuer: "https://clerk.oauth-unit.test",
  client_id: "Ky3rjdwV1MnwI7wU",
  app_url: "https://app.oauth-unit.test",
};

describe("cli_oauth_pkce_and_device_login_unit", () => {
  test("computes RFC 7636 S256 challenge and builds standard authorize URL", () => {
    // RFC 7636 Appendix B test vector.
    expect(pkceChallenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk")).toBe(
      "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
    );
    const pair = generatePkcePair();
    expect(pair.challenge).toBe(pkceChallenge(pair.verifier));
    const url = new URL(buildAuthorizeUrl(CFG, "http://127.0.0.1:43210/callback", pair));
    expect(url.origin + url.pathname).toBe("https://clerk.oauth-unit.test/oauth/authorize");
    expect(url.searchParams.get("client_id")).toBe(CFG.client_id);
    expect(url.searchParams.get("code_challenge_method")).toBe("S256");
    expect(url.searchParams.get("code_challenge")).toBe(pair.challenge);
    expect(url.searchParams.get("state")).toBe(pair.state);
    expect(url.searchParams.get("response_type")).toBe("code");
  });

  test("loopback callback rejects mismatched state (400) and accepts matching state + code", async () => {
    const callback = new LoginCallback("expected-state-token");
    try {
      const badState = await fetch(`${callback.callbackUrl}?code=abc&state=wrong-state`);
      expect(badState.status).toBe(400);
      expect(callback.waiting).toBe(true);

      const goodPromise = fetch(`${callback.callbackUrl}?code=good-auth-code&state=expected-state-token`);
      const decision = await callback.waitForDecision();
      expect(decision).toEqual({ status: CALLBACK_STATUS.approved, code: "good-auth-code" });
      callback.finish(true);
      const goodResp = await goodPromise;
      expect(goodResp.status).toBe(200);
      expect(await goodResp.text()).toContain("Authorization granted");
    } finally {
      await callback.close();
    }
  });

  test("exchanges PKCE authorization code with matching verifier and saves OIDC tokens", async () => {
    let seenCode = "";
    let seenVerifier = "";
    let seenChallenge = "";
    const saved: { token: string | null; refreshToken: string | null } = { token: null, refreshToken: null };
    const callbackState: { response: Promise<Response> | null } = { response: null };

    const oauthFetch: FetchImpl = async (url: string | URL | Request, init?: RequestInit) => {
      if (String(url).endsWith("/.well-known/openid-configuration")) {
        return new Response("not found", { status: 404 });
      }
      const params = new URLSearchParams(String(init?.body ?? ""));
      seenCode = params.get("code") ?? "";
      seenVerifier = params.get("code_verifier") ?? "";
      expect(pkceChallenge(seenVerifier)).toBe(seenChallenge);
      expect(params.get("grant_type")).toBe("authorization_code");
      expect(params.get("client_id")).toBe(CFG.client_id);
      return new Response(
        JSON.stringify({ id_token: TEST_JWT, refresh_token: TEST_REFRESH_TOKEN, access_token: "at", expires_in: 300 }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    };

    const browser = Layer.succeed(Browser, {
      open: (authorizeUrl) =>
        Effect.promise(async () => {
          const parsed = new URL(authorizeUrl);
          expect(parsed.searchParams.get("scope")).toContain("offline_access");
          seenChallenge = parsed.searchParams.get("code_challenge") ?? "";
          const redirectUri = parsed.searchParams.get("redirect_uri");
          const state = parsed.searchParams.get("state");
          if (redirectUri === null || state === null) {
            throw new Error("missing redirect_uri or state in authorize URL");
          }
          const bad = await fetch(`${redirectUri}?code=forged&state=tampered`);
          expect(bad.status).toBe(400);
          callbackState.response = fetch(`${redirectUri}?code=real-pkce-code&state=${encodeURIComponent(state)}`);
          return true;
        }),
    });

    const http = Layer.succeed(HttpClient, {
      request: <T>(input: HttpRequestInput) => {
        if (input.path === AUTH_CLI_CONFIG_PATH) return Effect.succeed(CFG as T);
        if (input.path === USERS_ME_PATH) {
          expect(input.token ? Redacted.value(input.token) : null).toBe(TEST_JWT);
          return Effect.succeed(IDENTITY as T);
        }
        if (input.path.split("?")[0] === "/v1/tenants/me/workspaces") {
          return Effect.succeed({ items: [], tenant_id: "t", total: null, next_cursor: null } as T);
        }
        return Effect.die(`unexpected ${input.path}`);
      },
    });

    const creds = Layer.succeed(Credentials, {
      getAccessToken: Effect.succeed(Option.none()),
      snapshot: Effect.succeed({
        accessToken: Option.none(),
        refreshToken: Option.none(),
        expiresAt: null,
        issuer: null,
        clientId: null,
        savedAt: null,
        apiUrl: null,
      }),
      saveAccessToken: (input) =>
        Effect.sync(() => {
          saved.token = Redacted.value(input.token);
          saved.refreshToken = input.refreshToken ? Redacted.value(input.refreshToken) : null;
        }),
      clearAccessToken: Effect.void,
    });

    const rec = makeRec();
    const exit = await Effect.runPromiseExit(
      loginEffect({ deviceAuth: false, noInput: false, force: true }).pipe(
        Effect.provide(
          Layer.mergeAll(
            http,
            inputAlwaysEmpty,
            outputLayer(rec),
            creds,
            browser,
            workspacesLayer,
            analyticsLayer,
            makeConfig({ deviceAuth: false, fetchImpl: oauthFetch }),
            telemetryLayer,
            stdinTty,
          ),
        ),
      ),
    );
    if (Exit.isFailure(exit)) throw new Error(Cause.pretty(exit.cause));
    if (callbackState.response === null) throw new Error("missing callback response");
    const cbResp = await callbackState.response;
    expect(cbResp.status).toBe(200);
    expect(await cbResp.text()).toContain("Authorization granted");
    expect(seenCode).toBe("real-pkce-code");
    expect(seenVerifier.length).toBeGreaterThan(20);
    expect(saved.token).toBe(TEST_JWT);
    expect(saved.refreshToken).toBe(TEST_REFRESH_TOKEN);
  });

  test("device grant points at <app_url>/oauth/device and handles authorization_pending, slow_down, and errors", async () => {
    expect(deviceVerificationUrl(CFG, "WXYZ-1234")).toBe(
      "https://app.oauth-unit.test/oauth/device?user_code=WXYZ-1234",
    );

    const sleptMs: number[] = [];
    let attempt = 0;
    const fetchPoll: FetchImpl = async () => {
      attempt += 1;
      if (attempt === 1) return new Response(JSON.stringify({ error: "authorization_pending" }), { status: 400 });
      if (attempt === 2) return new Response(JSON.stringify({ error: "slow_down" }), { status: 400 });
      return new Response(JSON.stringify({ id_token: TEST_JWT }), { status: 200 });
    };

    const tokens = await Effect.runPromise(
      pollDeviceToken(
        fetchPoll,
        CFG,
        {
          device_code: "dev_123",
          user_code: "WXYZ-1234",
          verification_uri: `${CFG.app_url}/oauth/device`,
          expires_in: 300,
          interval: 2,
        },
        undefined,
        async (ms) => {
          sleptMs.push(ms);
        },
      ),
    );
    expect(tokens.idToken).toBe(TEST_JWT);
    expect(sleptMs).toEqual([2000, 2000, 7000]);

    const deniedExit = await Effect.runPromiseExit(
      pollDeviceToken(
        async () => new Response(JSON.stringify({ error: "access_denied" }), { status: 400 }),
        CFG,
        { device_code: "d", user_code: "u", verification_uri: "", expires_in: 60, interval: 1 },
        undefined,
        async () => {},
      ),
    );
    expect(Exit.isFailure(deniedExit) && Option.getOrNull(Cause.findErrorOption(deniedExit.cause))).toBeInstanceOf(
      SessionAbortedError,
    );

    const expiredExit = await Effect.runPromiseExit(
      exchangeAuthCode(
        async () => new Response(JSON.stringify({ error: "invalid_grant" }), { status: 400 }),
        CFG,
        { code: "bad", verifier: "v", redirectUri: "http://127.0.0.1:1/callback" },
      ),
    );
    expect(Exit.isFailure(expiredExit) && Option.getOrNull(Cause.findErrorOption(expiredExit.cause))).toBeInstanceOf(
      AuthError,
    );
  });

  test("device grant --device-auth --json prints verification URL to stderr while stdout stays valid JSON", async () => {
    const rec = makeRec();
    const saved = { token: "" };
    const fetchImpl: FetchImpl = async (input) => {
      const url = String(input);
      if (url.endsWith("/oauth/device_authorization")) {
        return new Response(
          JSON.stringify({
            device_code: "dev_json",
            user_code: "JSON-9999",
            verification_uri: `${CFG.app_url}/oauth/device`,
            expires_in: 60,
            interval: 0.001,
          }),
          { status: 200 },
        );
      }
      return new Response(JSON.stringify({ id_token: TEST_JWT }), { status: 200 });
    };
    const http = Layer.succeed(HttpClient, {
      request: <T>(req: HttpRequestInput) => {
        if (req.path === AUTH_CLI_CONFIG_PATH) return Effect.succeed(CFG as T);
        if (req.path === USERS_ME_PATH) return Effect.succeed(IDENTITY as T);
        return Effect.succeed({ items: [], tenant_id: "t", total: null, next_cursor: null } as T);
      },
    });
    const creds = Layer.succeed(Credentials, {
      getAccessToken: Effect.succeed(Option.none()),
      snapshot: Effect.succeed({
        accessToken: Option.none(),
        refreshToken: Option.none(),
        expiresAt: null,
        issuer: null,
        clientId: null,
        savedAt: null,
        apiUrl: null,
      }),
      saveAccessToken: (p) =>
        Effect.sync(() => {
          saved.token = Redacted.value(p.token);
        }),
      clearAccessToken: Effect.void,
    });
    const jsonOut = Layer.succeed(Output, {
      ...outputDouble(),
      format: OUTPUT_FORMAT.json,
      warn: (msg) => Effect.sync(() => rec.stderr.push(msg)),
      success: (_msg, data) => Effect.sync(() => rec.stdout.push(JSON.stringify(data))),
    });
    const exit = await Effect.runPromiseExit(
      loginEffect({ deviceAuth: true, noInput: false, force: true }).pipe(
        Effect.provide(
          Layer.mergeAll(
            jsonOut,
            http,
            creds,
            workspacesLayer,
            inputAlwaysEmpty,
            Layer.succeed(Browser, { open: () => Effect.succeed(false) }),
            analyticsLayer,
            makeConfig({ deviceAuth: true, jsonMode: true, fetchImpl }),
            telemetryLayer,
            stdinTty,
          ),
        ),
      ),
    );
    if (Exit.isFailure(exit)) throw new Error(Cause.pretty(exit.cause));
    expect(rec.stderr.some((l) => l.includes("JSON-9999"))).toBe(true);
    expect(() => JSON.parse(rec.stdout.join(""))).not.toThrow();
    expect(saved.token).toBe(TEST_JWT);
  });
});
