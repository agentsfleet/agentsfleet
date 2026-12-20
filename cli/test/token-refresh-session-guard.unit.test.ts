import type { FetchImpl } from "../src/lib/http.ts";
import type { CliConfigShape } from "../src/services/config.ts";
import type { CredentialsSnapshot } from "../src/services/credentials.ts";
import { describe, expect, test } from "bun:test";
import { Cause, Effect, Exit, Layer, Option, Redacted } from "effect";

import { RETRY_LOGIN } from "../src/commands/auth/login-oauth.ts";
import { refreshStoredTokenIfNeeded } from "../src/commands/auth/token-refresh.ts";
import { AuthError } from "../src/errors/index.ts";
import { CliConfig } from "../src/services/config.ts";
import { Credentials } from "../src/services/credentials.ts";

const ISSUER = "https://clerk.example.test";
const CLIENT_ID = "cli_client_1";
const API_URL = "https://api-a.example.test";
const USER_A_OLD = makeJwt({ sub: "user_a", exp: 10 }, "sig_a_old");
const USER_A_FRESH = makeJwt({ sub: "user_a", exp: 4_000_000_000 }, "sig_a_fresh");
const USER_B_FRESH = makeJwt({ sub: "user_b", exp: 4_000_000_000 }, "sig_b_fresh");
const NO_SUB_OLD = makeJwt({ exp: 10 }, "sig_no_sub_old");
const NO_SUB_FRESH = makeJwt({ exp: 4_000_000_000 }, "sig_no_sub_fresh");

describe("refreshStoredTokenIfNeeded session identity guard", () => {
  const cases: ReadonlyArray<{
    readonly name: string;
    readonly originalToken?: string;
    readonly latestOverrides: Partial<CredentialsSnapshot>;
  }> = [
    {
      name: "refuses when another terminal switched to a different apiUrl",
      latestOverrides: {
        apiUrl: "https://api-b.example.test",
        accessToken: Option.some(Redacted.make(USER_A_FRESH)),
        expiresAt: Date.now() + 600_000,
      },
    },
    {
      name: "refuses when another terminal switched to a different issuer",
      latestOverrides: {
        issuer: "https://clerk-b.example.test",
        accessToken: Option.some(Redacted.make(USER_A_FRESH)),
        expiresAt: Date.now() + 600_000,
      },
    },
    {
      name: "refuses when another terminal switched to a different clientId",
      latestOverrides: {
        clientId: "cli_client_2",
        accessToken: Option.some(Redacted.make(USER_A_FRESH)),
        expiresAt: Date.now() + 600_000,
      },
    },
    {
      name: "refuses when another terminal logged in as a different user",
      latestOverrides: {
        accessToken: Option.some(Redacted.make(USER_B_FRESH)),
        expiresAt: Date.now() + 600_000,
      },
    },
    {
      name: "refuses when another terminal replaced the session with an API key",
      latestOverrides: {
        accessToken: Option.some(Redacted.make("ak_live_replacement")),
        refreshToken: Option.none(),
        expiresAt: null,
      },
    },
    {
      name: "refuses when both original and refreshed tokens lack a sub claim",
      originalToken: NO_SUB_OLD,
      latestOverrides: {
        accessToken: Option.some(Redacted.make(NO_SUB_FRESH)),
        expiresAt: Date.now() + 600_000,
      },
    },
  ];

  for (const item of cases) {
    test(item.name, async () => {
      let fetchCalls = 0;
      const originalToken = item.originalToken ?? USER_A_OLD;
      const original = makeSnapshot({ accessToken: Option.some(Redacted.make(originalToken)) });
      const latest = makeSnapshot(item.latestOverrides);
      const credsLayer = Layer.succeed(Credentials, {
        getAccessToken: Effect.succeed(latest.accessToken),
        snapshot: Effect.succeed(latest),
        saveAccessToken: () => Effect.void,
        clearAccessToken: Effect.void,
        withRefreshLock: (eff) => eff,
      });
      const exit = await Effect.runPromiseExit(
        refreshStoredTokenIfNeeded(original, Redacted.make(originalToken)).pipe(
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
      expect((err as AuthError).code).toBe("UZ-AUTH-025");
      expect((err as AuthError).suggestion).toBe(RETRY_LOGIN);
      expect((err as AuthError).detail).toContain("changed while refreshing");
    });
  }
});

function makeJwt(payload: Record<string, unknown>, sig: string): string {
  return [
    Buffer.from(JSON.stringify({ alg: "RS256" })).toString("base64url"),
    Buffer.from(JSON.stringify(payload)).toString("base64url"),
    sig,
  ].join(".");
}

function makeSnapshot(overrides: Partial<CredentialsSnapshot> = {}): CredentialsSnapshot {
  return {
    accessToken: Option.some(Redacted.make(USER_A_OLD)),
    refreshToken: Option.some(Redacted.make("rt_old")),
    expiresAt: Date.now() - 10_000,
    issuer: ISSUER,
    clientId: CLIENT_ID,
    savedAt: Date.now() - 120_000,
    apiUrl: API_URL,
    ...overrides,
  };
}

function makeConfigLayer(fetchImpl: FetchImpl): Layer.Layer<CliConfig> {
  return Layer.succeed(CliConfig, {
    apiUrl: API_URL,
    dashboardUrl: "https://app.example.test",
    accessToken: Option.none(),
    jsonMode: false,
    deviceAuth: true,
    telemetryPosthogKey: "",
    telemetryPosthogHost: API_URL,
    fetchImpl,
  } satisfies CliConfigShape);
}
