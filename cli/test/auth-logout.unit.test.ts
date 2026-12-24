// What `agentsfleet logout` ends, and what it deliberately leaves alone.
//
// Logout revokes this machine's OAuth refresh token at Clerk (`/oauth/token/revoke`)
// when stored, and always clears local state without touching any browser
// session or failing offline.

import { describe, test, expect } from "bun:test";
import { Effect, Exit, Layer, Option, Redacted } from "effect";
import { logoutEffect } from "../src/commands/auth/logout.ts";
import { Analytics } from "../src/services/telemetry/analytics.service.ts";
import { CliConfig } from "../src/services/config.ts";
import { Credentials } from "../src/services/credentials.ts";
import { Output, OUTPUT_FORMAT } from "../src/services/output.ts";
import type { FetchImpl } from "../src/lib/http.ts";
import { outputDouble } from "./helpers-output-double.ts";
import { type CliError } from "../src/errors/index.ts";
import { FIXTURE_CREDENTIAL, useFreshStateDir } from "./helpers-cli-state.ts";

useFreshStateDir();

const ISSUER = "https://clerk.logout-test.local";
const CLIENT_ID = "cli_client_logout";
const REFRESH_TOKEN = "rt_logout_fixture";
const REVOKE_URL = `${ISSUER}/oauth/token/revoke`;

interface OAuthCall {
  readonly url: string;
  readonly body: string;
}

interface Rec {
  readonly stdout: string[];
  readonly stderr: string[];
  readonly cleared: string[];
  readonly calls: OAuthCall[];
}

const makeRec = (): Rec => ({ stdout: [], stderr: [], cleared: [], calls: [] });

const outputLayer = (rec: Rec, jsonMode = false): Layer.Layer<Output> =>
  Layer.succeed(Output, {
    ...outputDouble({ jsonMode }),
    format: jsonMode ? OUTPUT_FORMAT.json : OUTPUT_FORMAT.text,
    info: (l: string) => Effect.sync(() => void rec.stdout.push(l)),
    success: (l: string, data?: unknown) =>
      Effect.sync(() =>
        void rec.stdout.push(jsonMode ? JSON.stringify(data ?? { message: l }) : l),
      ),
    warn: (l: string) => Effect.sync(() => void rec.stderr.push(l)),
    error: (l: string) => Effect.sync(() => void rec.stderr.push(l)),
    printJson: (v: unknown) =>
      Effect.sync(() => void rec.stdout.push(JSON.stringify(v))),
  } as unknown as Output);

const analyticsLayer: Layer.Layer<Analytics> = Layer.succeed(Analytics, {
  capture: () => Effect.void,
  identify: () => Effect.void,
  alias: () => Effect.void,
  flush: Effect.void,
} as unknown as Analytics);

const credentialsLayer = (
  rec: Rec,
  opts: {
    readonly token: string | null;
    readonly refreshToken: string | null;
    readonly issuer: string | null;
    readonly clientId: string | null;
  },
): Layer.Layer<Credentials> =>
  Layer.succeed(Credentials, {
    getAccessToken: Effect.sync(() =>
      opts.token === null
        ? Option.none<Redacted.Redacted<string>>()
        : Option.some(Redacted.make(opts.token)),
    ),
    snapshot: Effect.sync(() => ({
      accessToken:
        opts.token === null
          ? Option.none<Redacted.Redacted<string>>()
          : Option.some(Redacted.make(opts.token)),
      refreshToken:
        opts.refreshToken === null
          ? Option.none<Redacted.Redacted<string>>()
          : Option.some(Redacted.make(opts.refreshToken)),
      expiresAt: null,
      issuer: opts.issuer,
      clientId: opts.clientId,
      savedAt: null,
      apiUrl: null,
    })),
    saveAccessToken: () => Effect.void,
    clearAccessToken: Effect.sync(() => void rec.cleared.push("clear")),
  });

const makeFetch = (rec: Rec, failRevoke = false): FetchImpl =>
  async (url: string | URL | Request, init?: RequestInit) => {
    const target = typeof url === "string" ? url : url instanceof URL ? url.toString() : url.url;
    rec.calls.push({ url: target, body: String(init?.body ?? "") });
    if (failRevoke) {
      return new Response(JSON.stringify({ error: "revoke_refused" }), { status: 500 });
    }
    return new Response("{}", { status: 200 });
  };

const configLayer = (rec: Rec, jsonMode = false, failRevoke = false): Layer.Layer<CliConfig> =>
  Layer.succeed(CliConfig, {
    apiUrl: "https://api.test.local",
    dashboardUrl: "https://dash.test.local",
    accessToken: Option.none(),
    jsonMode,
    deviceAuth: false,
    fetchImpl: makeFetch(rec, failRevoke),
    telemetryPosthogKey: "phc_test",
    telemetryPosthogHost: "https://us.i.posthog.com",
  } as unknown as CliConfig);

const runLogout = (
  rec: Rec,
  opts: {
    readonly token?: string | null;
    readonly refreshToken?: string | null;
    readonly issuer?: string | null;
    readonly clientId?: string | null;
    readonly failRevoke?: boolean;
    readonly jsonMode?: boolean;
  } = {},
): Promise<Exit.Exit<void, CliError>> =>
  Effect.runPromiseExit(
    logoutEffect({ all: false }).pipe(
      Effect.provide(
        credentialsLayer(rec, {
          token: opts.token === undefined ? FIXTURE_CREDENTIAL : opts.token,
          refreshToken: opts.refreshToken === undefined ? REFRESH_TOKEN : opts.refreshToken,
          issuer: opts.issuer === undefined ? ISSUER : opts.issuer,
          clientId: opts.clientId === undefined ? CLIENT_ID : opts.clientId,
        }),
      ),
      Effect.provide(outputLayer(rec, opts.jsonMode ?? false)),
      Effect.provide(analyticsLayer),
      Effect.provide(configLayer(rec, opts.jsonMode ?? false, opts.failRevoke ?? false)),
    ) as Effect.Effect<void, CliError, never>,
  );

describe("test_logout_revokes_and_clears", () => {
  test("logout revokes this machine's OAuth refresh token, then clears local state", async () => {
    const rec = makeRec();
    const exit = await runLogout(rec);
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(rec.calls).toHaveLength(1);
    expect(rec.calls[0]?.url).toBe(REVOKE_URL);
    expect(rec.calls[0]?.body).toContain(`token=${REFRESH_TOKEN}`);
    expect(rec.calls[0]?.body).toContain("token_type_hint=refresh_token");
    expect(rec.cleared).toEqual(["clear"]);
  });

  test("logout touches only the OAuth refresh-token revoke endpoint", async () => {
    const rec = makeRec();
    await runLogout(rec);
    expect(rec.calls.map((c) => c.url)).toEqual([REVOKE_URL]);
  });

  test("logout with nothing stored exits zero and makes no network call", async () => {
    const rec = makeRec();
    const exit = await runLogout(rec, { token: null, refreshToken: null, issuer: null, clientId: null });
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(rec.calls).toEqual([]);
    expect(rec.cleared).toEqual(["clear"]);
  });

  test("a refused revoke still clears local state and warns", async () => {
    const rec = makeRec();
    const exit = await runLogout(rec, { failRevoke: true });
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(rec.cleared).toEqual(["clear"]);
    const warning = rec.stderr.join("\n");
    expect(warning).toContain("revoke_refused");
    expect(warning).toContain("dashboard");
  });

  test("the JSON envelope reports the credential revoke outcome", async () => {
    const rec = makeRec();
    await runLogout(rec, { failRevoke: true, jsonMode: true });
    const body = JSON.parse(rec.stdout.join("")) as {
      logged_out: boolean;
      credential_revoke: string;
    };
    expect(body.logged_out).toBe(true);
    expect(body.credential_revoke).toBe("failed");
  });
});
