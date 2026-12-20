// Effect-shaped auth handler tests for `logoutEffect`.

import { describe, test, expect } from "bun:test";
import { Effect, Exit, Layer, Option, Redacted } from "effect";
import { logoutEffect } from "../src/commands/auth/logout.ts";
import { OUTPUT_FORMAT } from "../src/services/output.ts";
import { CliConfig } from "../src/services/config.ts";
import type { FetchImpl } from "../src/lib/http.ts";
import {
  makeRecorder,
  outputLayer,
  analyticsLayer,
  type FakeCredsState,
  credentialsLayer,
  configLayer,
  unused,
  runWith,
} from "./helpers-auth-effect.ts";

const configWithFetch = (fetchImpl: FetchImpl): Layer.Layer<CliConfig> =>
  Layer.succeed(CliConfig, {
    apiUrl: "https://api.test.local",
    dashboardUrl: "https://dash.test.local",
    accessToken: Option.none(),
    jsonMode: false,
    deviceAuth: false,
    fetchImpl,
    telemetryPosthogKey: "phc_test",
    telemetryPosthogHost: "https://us.i.posthog.com",
  });

describe("logoutEffect", () => {
  test("clears credentials and emits logout_completed event", async () => {
    const rec = makeRecorder();
    const fakeCreds: FakeCredsState = {
      token: Option.some(Redacted.make("test.jwt.token")),
      refreshToken: Option.some(Redacted.make("rt_1")),
      issuer: "https://clerk.test.local",
      clientId: "cli_1",
      savedAt: 1700000000000,
      apiUrl: "https://api.test.local",
    };
    const program = logoutEffect().pipe(
      Effect.provide(configWithFetch(async () => new Response("{}", { status: 200 }))),
      Effect.provide(credentialsLayer(fakeCreds, rec)),
      Effect.provide(outputLayer(rec)),
      Effect.provide(analyticsLayer(rec)),
    );
    const exit = await runWith(program);
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(rec.credentialOps).toEqual(["clear"]);
    expect(rec.events.length).toBe(1);
    expect(rec.events[0]?.event).toBe("logout_completed");
    expect(rec.stdout.some((line) => line.includes("ok: logout complete"))).toBe(true);
  });

  test("emits JSON envelope in jsonMode", async () => {
    const rec = makeRecorder();
    const fakeCreds: FakeCredsState = {
      token: Option.some(Redacted.make("test.jwt.token")),
      savedAt: 1700000000000,
      apiUrl: "https://api.test.local",
    };
    const program = logoutEffect().pipe(
      Effect.provide(configLayer({ jsonMode: true })),
      Effect.provide(credentialsLayer(fakeCreds, rec)),
      Effect.provide(outputLayer(rec, OUTPUT_FORMAT.json)),
      Effect.provide(analyticsLayer(rec)),
    );
    await runWith(program);
    expect(rec.stdout.some((line) => line.includes("\"logged_out\":true"))).toBe(true);
  });

  test("--all rejected with ValidationError", async () => {
    const rec = makeRecorder();
    const fakeCreds: FakeCredsState = {
      token: Option.some(Redacted.make("test.jwt.token")),
      savedAt: 1700000000000,
      apiUrl: "https://api.test.local",
    };
    const program = logoutEffect({ all: true }).pipe(
      Effect.provide(configLayer()),
      Effect.provide(credentialsLayer(fakeCreds, rec)),
      Effect.provide(outputLayer(rec)),
      Effect.provide(analyticsLayer(rec)),
    );
    const exit = await runWith(program);
    expect(Exit.isFailure(exit)).toBe(true);
    expect(rec.credentialOps).toEqual([]);
  });

  test("server-side revoke failure still clears local credentials + warns", async () => {
    const rec = makeRecorder();
    const fakeCreds: FakeCredsState = {
      token: Option.some(Redacted.make("test.jwt.token")),
      refreshToken: Option.some(Redacted.make("rt_fail")),
      issuer: "https://clerk.test.local",
      clientId: "cli_1",
      savedAt: 1700000000000,
      apiUrl: "https://api.test.local",
    };
    const program = logoutEffect().pipe(
      Effect.provide(configWithFetch(async () => new Response("server down", { status: 500 }))),
      Effect.provide(credentialsLayer(fakeCreds, rec)),
      Effect.provide(outputLayer(rec)),
      Effect.provide(analyticsLayer(rec)),
    );
    const exit = await runWith(program);
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(rec.credentialOps).toEqual(["clear"]);
    expect(rec.stderr.some((line) => line.includes("this machine's refresh token could not be revoked"))).toBe(true);
  });
});

void unused;
