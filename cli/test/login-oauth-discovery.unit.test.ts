// Provider-agnostic OIDC discovery (`/.well-known/openid-configuration`) tests
// covering Rauthy `/oidc/*` endpoints, Clerk fallback, unsafe URL guards, and
// persisted token/revocation endpoints across refresh and logout.

import type { CliOAuthConfig } from "../src/commands/auth/login-oauth.ts";
import type { FetchImpl } from "../src/lib/http.ts";

import { describe, expect, test } from "bun:test";
import { Cause, Effect, Exit, Option, Redacted } from "effect";
import {
  buildAuthorizeUrl,
  exchangeAuthCode,
  generatePkcePair,
} from "../src/commands/auth/login-oauth.ts";
import {
  refreshIdToken,
  revokeRefreshToken,
} from "../src/commands/auth/login-oauth-refresh.ts";
import {
  defaultOidcEndpoints,
  discoverOidcEndpoints,
  isSameOriginEndpoint,
  isSafeVerificationUrl,
} from "../src/commands/auth/login-oauth-discovery.ts";
import {
  deviceVerificationUrl,
  pollDeviceToken,
  startDeviceAuthorization,
} from "../src/commands/auth/login-oauth-device.ts";
import { AuthError } from "../src/errors/index.ts";
import { Credentials, credentialsLayer } from "../src/services/credentials.ts";
import { FIXTURE_CREDENTIAL, useFreshStateDir } from "./helpers-cli-state.ts";

const RAUTHY_ISSUER = "http://127.0.0.1:7009/auth/v1";
const CLERK_ISSUER = "https://clerk.example.test";
const TEST_JWT = FIXTURE_CREDENTIAL;

useFreshStateDir();

describe("OIDC discovery and Rauthy endpoint routing", () => {
  test("discoverOidcEndpoints reads Rauthy /oidc/* endpoints and enables provider device verification", async () => {
    const fetchFn: FetchImpl = async (url) => {
      expect(String(url)).toBe(`${RAUTHY_ISSUER}/.well-known/openid-configuration`);
      return new Response(
        JSON.stringify({
          issuer: `${RAUTHY_ISSUER}/`,
          authorization_endpoint: `${RAUTHY_ISSUER}/oidc/authorize/`,
          token_endpoint: `${RAUTHY_ISSUER}/oidc/token`,
          device_authorization_endpoint: `${RAUTHY_ISSUER}/oidc/device`,
          revocation_endpoint: `${RAUTHY_ISSUER}/oidc/revoke`,
        }),
        { status: 200, headers: { "Content-Type": "application/json" } },
      );
    };

    const controller = new AbortController();
    const discovered = await discoverOidcEndpoints(fetchFn, `${RAUTHY_ISSUER}/`, controller.signal);
    expect(discovered).toEqual({
      authorizationEndpoint: `${RAUTHY_ISSUER}/oidc/authorize`,
      tokenEndpoint: `${RAUTHY_ISSUER}/oidc/token`,
      deviceAuthorizationEndpoint: `${RAUTHY_ISSUER}/oidc/device`,
      revocationEndpoint: `${RAUTHY_ISSUER}/oidc/revoke`,
      useProviderDeviceVerification: true,
    });

    const cfg: CliOAuthConfig = {
      issuer: RAUTHY_ISSUER,
      client_id: "agentsfleet-cli",
      app_url: "http://127.0.0.1:7009",
      endpoints: discovered,
    };
    const pkce = generatePkcePair();
    expect(buildAuthorizeUrl(cfg, "http://127.0.0.1:41234/callback", pkce)).toStartWith(
      `${RAUTHY_ISSUER}/oidc/authorize?`,
    );

    expect(
      deviceVerificationUrl(cfg, "ABCD-1234", {
        verification_uri: `${RAUTHY_ISSUER}/oidc/device`,
        verification_uri_complete: `${RAUTHY_ISSUER}/oidc/device?user_code=ABCD-1234`,
      }),
    ).toBe(`${RAUTHY_ISSUER}/oidc/device?user_code=ABCD-1234`);
    expect(
      deviceVerificationUrl(cfg, "ABCD-1234", {
        verification_uri: `${RAUTHY_ISSUER}/oidc/device`,
        verification_uri_complete: "http://evil.example/device?code=1",
      }),
    ).toBe(`${RAUTHY_ISSUER}/oidc/device`);
    expect(
      deviceVerificationUrl(cfg, "ABCD-1234", {
        verification_uri: "http://evil.example/device",
      }),
    ).toBe("http://127.0.0.1:7009/oauth/device?user_code=ABCD-1234");
  });

  test("discoverOidcEndpoints falls back cleanly on unsafe issuer, HTTP error, non-object JSON, or network error", async () => {
    const fallbackClerk = defaultOidcEndpoints(CLERK_ISSUER);
    let calls = 0;
    const countingFetch: FetchImpl = async () => {
      calls += 1;
      return new Response("{}", { status: 200 });
    };
    expect(await discoverOidcEndpoints(countingFetch, "http://evil.example")).toEqual(
      defaultOidcEndpoints("http://evil.example"),
    );
    expect(calls).toBe(0);

    expect(
      await discoverOidcEndpoints(async () => new Response("nope", { status: 404 }), CLERK_ISSUER),
    ).toEqual(fallbackClerk);
    expect(
      await discoverOidcEndpoints(async () => new Response("[]", { status: 200 }), CLERK_ISSUER),
    ).toEqual(fallbackClerk);
    expect(
      await discoverOidcEndpoints(
        async () => {
          throw new Error("offline");
        },
        CLERK_ISSUER,
      ),
    ).toEqual(fallbackClerk);

    // Mismatched or missing issuer rejects the discovery document cleanly.
    expect(
      await discoverOidcEndpoints(
        async () =>
          new Response(
            JSON.stringify({
              issuer: "https://other.example.test",
              authorization_endpoint: `${CLERK_ISSUER}/oidc/authorize`,
            }),
            { status: 200 },
          ),
        CLERK_ISSUER,
      ),
    ).toEqual(fallbackClerk);

    // Partial, off-origin, or unsafe endpoints fall back individually, and Clerk device endpoint keeps app_url branding.
    const partial = await discoverOidcEndpoints(
      async () =>
        new Response(
          JSON.stringify({
            issuer: CLERK_ISSUER,
            authorization_endpoint: "https://evil.example/auth",
            token_endpoint: 123,
            device_authorization_endpoint: `${CLERK_ISSUER}/oauth/device_authorization`,
          }),
          { status: 200 },
        ),
      CLERK_ISSUER,
    );
    expect(partial).toEqual(fallbackClerk);
  });

  test("isSameOriginEndpoint and isSafeVerificationUrl pin endpoints to the issuer origin", () => {
    expect(isSameOriginEndpoint("https://id.example.test/oidc/token", "https://id.example.test")).toBe(true);
    expect(isSameOriginEndpoint("https://evil.example.test/oidc/token", "https://id.example.test")).toBe(false);
    expect(isSameOriginEndpoint("http://127.0.0.1:7009/oidc/token", "https://id.example.test")).toBe(false);
    expect(isSafeVerificationUrl("https://id.example.test/oidc/device?code=ABCD", "https://id.example.test")).toBe(true);
    expect(isSafeVerificationUrl("http://127.0.0.1:7009/auth/v1/oidc/device?code=1", RAUTHY_ISSUER)).toBe(true);
    expect(isSafeVerificationUrl("http://localhost:7009/device", "http://localhost:7009")).toBe(true);
    expect(isSafeVerificationUrl("http://[::1]:7009/device", "http://[::1]:7009")).toBe(true);
    expect(isSafeVerificationUrl("https://evil.example.test/device", "https://id.example.test")).toBe(false);
    expect(isSafeVerificationUrl("https://user:pass@id.example.test/device", "https://id.example.test")).toBe(false);
    expect(isSafeVerificationUrl("http://remote.example.test/device", "http://remote.example.test")).toBe(false);
    expect(isSafeVerificationUrl("not a url", "https://id.example.test")).toBe(false);
  });

  test("exchange, device flow, refresh, and revoke honor discovered Rauthy endpoints and reject unsafe overrides", async () => {
    const endpoints = {
      authorizationEndpoint: `${RAUTHY_ISSUER}/oidc/authorize`,
      tokenEndpoint: `${RAUTHY_ISSUER}/oidc/token`,
      deviceAuthorizationEndpoint: `${RAUTHY_ISSUER}/oidc/device`,
      revocationEndpoint: `${RAUTHY_ISSUER}/oidc/revoke`,
      useProviderDeviceVerification: true,
    };
    const cfg: CliOAuthConfig = {
      issuer: RAUTHY_ISSUER,
      client_id: "rauthy_cli",
      app_url: "http://127.0.0.1:7009",
      endpoints,
    };
    const seenUrls: string[] = [];
    const fetchFn: FetchImpl = async (url) => {
      const target = String(url);
      seenUrls.push(target);
      if (target === endpoints.deviceAuthorizationEndpoint) {
        return new Response(
          JSON.stringify({
            device_code: "dev_r",
            user_code: "RAUT-HY01",
            verification_uri: `${RAUTHY_ISSUER}/oidc/device`,
            expires_in: 60,
            interval: 1,
          }),
          { status: 200 },
        );
      }
      return new Response(
        JSON.stringify({ id_token: TEST_JWT, refresh_token: "rt_rauthy", expires_in: 300 }),
        { status: 200 },
      );
    };

    const exchanged = await Effect.runPromise(
      exchangeAuthCode(fetchFn, cfg, {
        code: "c1",
        verifier: "v1",
        redirectUri: "http://127.0.0.1:41234/callback",
      }),
    );
    expect(exchanged.idToken).toBe(TEST_JWT);

    const deviceAuth = await Effect.runPromise(startDeviceAuthorization(fetchFn, cfg));
    const polled = await Effect.runPromise(
      pollDeviceToken(fetchFn, cfg, deviceAuth, undefined, async () => {}),
    );
    expect(polled.idToken).toBe(TEST_JWT);

    const refreshed = await Effect.runPromise(
      refreshIdToken(fetchFn, {
        issuer: RAUTHY_ISSUER,
        clientId: "rauthy_cli",
        refreshToken: "rt_rauthy",
        tokenEndpoint: endpoints.tokenEndpoint,
      }),
    );
    expect(refreshed.idToken).toBe(TEST_JWT);

    const revokeResult = await Effect.runPromise(
      revokeRefreshToken(fetchFn, {
        issuer: RAUTHY_ISSUER,
        clientId: "rauthy_cli",
        refreshToken: "rt_rauthy",
        revocationEndpoint: endpoints.revocationEndpoint,
      }),
    );
    expect(revokeResult).toBeNull();
    expect(seenUrls).toEqual([
      endpoints.tokenEndpoint,
      endpoints.deviceAuthorizationEndpoint,
      endpoints.tokenEndpoint,
      endpoints.tokenEndpoint,
      endpoints.revocationEndpoint,
    ]);

    const unsafeRefresh = await Effect.runPromiseExit(
      refreshIdToken(fetchFn, {
        issuer: RAUTHY_ISSUER,
        clientId: "rauthy_cli",
        refreshToken: "rt_rauthy",
        tokenEndpoint: "https://evil.example/token",
      }),
    );
    expect(
      Exit.isFailure(unsafeRefresh) &&
        Option.getOrNull(Cause.findErrorOption(unsafeRefresh.cause)),
    ).toBeInstanceOf(AuthError);

    expect(
      await Effect.runPromise(
        revokeRefreshToken(fetchFn, {
          issuer: RAUTHY_ISSUER,
          clientId: "rauthy_cli",
          refreshToken: "rt_rauthy",
          revocationEndpoint: "https://evil.example/revoke",
        }),
      ),
    ).toContain("unsafe");
  });

  test("Credentials persists and validates discovered tokenEndpoint and revocationEndpoint", async () => {
    const snap = await Effect.runPromise(
      Effect.provide(
        Effect.gen(function* () {
          const creds = yield* Credentials;
          yield* creds.saveAccessToken({
            token: Redacted.make(TEST_JWT),
            refreshToken: Redacted.make("rt_1"),
            expiresAt: 1_900_000_000_000,
            issuer: RAUTHY_ISSUER,
            clientId: "rauthy_cli",
            tokenEndpoint: `${RAUTHY_ISSUER}/oidc/token`,
            revocationEndpoint: `${RAUTHY_ISSUER}/oidc/revoke`,
            apiUrl: "http://127.0.0.1:7006",
          });
          return yield* creds.snapshot;
        }),
        credentialsLayer(process.env),
      ),
    );
    expect(snap.tokenEndpoint).toBe(`${RAUTHY_ISSUER}/oidc/token`);
    expect(snap.revocationEndpoint).toBe(`${RAUTHY_ISSUER}/oidc/revoke`);
  });
});
