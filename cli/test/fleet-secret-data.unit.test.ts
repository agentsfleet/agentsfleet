// Unit tests for parseDataObject error paths and resolveDataSource missing-data
// path in fleet_secret.ts. These are exercised by calling the exported
// secretAddEffectFromFlags with test layers and specific data values.
// Also covers the JSON-mode already-exists skip output path, which is now
// driven by the endpoint's `UZ-VAULT-005` rather than by a preflight read.

import { describe, test, expect } from "bun:test";
import { Cause, Effect, Exit, Layer, Option, Redacted } from "effect";

import { secretAddEffectFromFlags } from "../src/commands/secret/secret.ts";
import { CliConfig } from "../src/services/config.ts";
import { Credentials } from "../src/services/credentials.ts";
import { HttpClient } from "../src/services/http-client.ts";
import { Output, OUTPUT_FORMAT, type OutputFormat } from "../src/services/output.ts";
import { outputDouble } from "./helpers-output-double.ts";
import { Workspaces } from "../src/services/workspaces.ts";
import { ServerError, ValidationError, type CliError } from "../src/errors/index.ts";

// ---------------------------------------------------------------------------
// Layer factories (minimal — only what addEffect needs)
// ---------------------------------------------------------------------------

const makeOutputLayer = (
  captured: string[],
  format: OutputFormat = OUTPUT_FORMAT.text,
): Layer.Layer<Output> =>
  Layer.succeed(Output, {
    ...outputDouble({ format }),
    format,
    intro: (msg) => Effect.sync(() => { captured.push(msg); }),
    info: (msg) => Effect.sync(() => { captured.push(msg); }),
    success: (msg, data) =>
      Effect.sync(() =>
        captured.push(
          format === OUTPUT_FORMAT.json
            ? JSON.stringify(data ?? { message: msg })
            : `ok: ${msg}`,
        ),
      ),
    warn: (msg) => Effect.sync(() => { captured.push(msg); }),
    error: (msg) => Effect.sync(() => { captured.push(msg); }),
    outro: (msg) => Effect.sync(() => { captured.push(msg); }),
    printJson: (p) => Effect.sync(() => { captured.push(JSON.stringify(p)); }),
    printJsonErr: (p) => Effect.sync(() => { captured.push(JSON.stringify(p)); }),
    printKeyValue: (r) => Effect.sync(() => { captured.push(JSON.stringify(r)); }),
    printSection: (t) => Effect.sync(() => { captured.push(t); }),
    printTable: (_cols, rows) =>
      Effect.sync(() => { for (const row of rows) captured.push(JSON.stringify(row)); }),
  });

const makeConfigLayer = (jsonMode = false): Layer.Layer<CliConfig> =>
  Layer.succeed(CliConfig, {
    apiUrl: "https://api.test.local",
    dashboardUrl: "https://dash.test.local",
    accessToken: Option.some(Redacted.make("header.payload.sig")),
    jsonMode,
    deviceAuth: true,
    telemetryPosthogKey: "phc_test",
    telemetryPosthogHost: "https://us.i.posthog.com",
  });

const makeCredsLayer = (): Layer.Layer<Credentials> =>
  Layer.succeed(Credentials, {
    getAccessToken: Effect.succeed(Option.some(Redacted.make("header.payload.sig"))),
    snapshot: Effect.succeed({ accessToken: Option.some(Redacted.make("header.payload.sig")), refreshToken: Option.none(), expiresAt: null, issuer: null, clientId: null, savedAt: null, apiUrl: null }),
    saveAccessToken: () => Effect.void,
    clearAccessToken: Effect.void,
  });

const makeWsLayer = (wsId: string): Layer.Layer<Workspaces> =>
  Layer.succeed(Workspaces, {
    load: Effect.succeed({
      current_workspace_id: wsId,
      items: [{ workspace_id: wsId, name: "test-ws", created_at: new Date().toISOString() }],
    }),
    save: () => Effect.void,
  });

/** The responder may FAIL — `secret create` now learns that a name is taken
 *  from the endpoint's `UZ-VAULT-005` rather than from a preflight read. */
const makeHttpLayer = (
  responder: (input: { path: string; method?: string }) => Effect.Effect<unknown, CliError>,
): Layer.Layer<HttpClient> =>
  Layer.succeed(HttpClient, {
    request: (input) => responder(input) as Effect.Effect<never, never>,
  });

const WS_ID = "ws_data_unit_test";

const runAdd = (
  flags: Parameters<typeof secretAddEffectFromFlags>[0],
  captured: string[],
  jsonMode = false,
  responder?: (input: { path: string; method?: string }) => Effect.Effect<unknown, CliError>,
): Promise<Exit.Exit<void, CliError>> => {
  const http = makeHttpLayer(responder ?? (() => Effect.succeed({})));
  return Effect.runPromiseExit(
    secretAddEffectFromFlags(flags).pipe(
      Effect.provide(makeConfigLayer(jsonMode)),
      Effect.provide(makeCredsLayer()),
      Effect.provide(http),
      Effect.provide(
        makeOutputLayer(
          captured,
          jsonMode ? OUTPUT_FORMAT.json : OUTPUT_FORMAT.text,
        ),
      ),
      Effect.provide(makeWsLayer(WS_ID)),
    ),
  );
};

// ---------------------------------------------------------------------------
// parseDataObject error paths (lines 45-46, 50, 54-57)
// ---------------------------------------------------------------------------

describe("parseDataObject error paths", () => {
  test("fails with ValidationError when --data is invalid JSON (lines 45-46)", async () => {
    const captured: string[] = [];
    const exit = await runAdd({ name: "k", data: "not-json" }, captured);
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      const err = Option.getOrNull(Cause.findErrorOption(exit.cause));
      expect(err).toBeInstanceOf(ValidationError);
      if (err instanceof ValidationError) {
        expect(err.detail).toMatch(/not valid JSON/i);
      }
    }
  });

  test("fails with ValidationError when --data is a JSON string scalar (line 50)", async () => {
    const captured: string[] = [];
    const exit = await runAdd({ name: "k", data: '"just-a-string"' }, captured);
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      const err = Option.getOrNull(Cause.findErrorOption(exit.cause));
      expect(err).toBeInstanceOf(ValidationError);
      if (err instanceof ValidationError) {
        expect(err.detail).toMatch(/JSON object/i);
      }
    }
  });

  test("fails with ValidationError when --data is a JSON array (line 50)", async () => {
    const captured: string[] = [];
    const exit = await runAdd({ name: "k", data: "[1,2,3]" }, captured);
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      const err = Option.getOrNull(Cause.findErrorOption(exit.cause));
      expect(err).toBeInstanceOf(ValidationError);
      if (err instanceof ValidationError) {
        expect(err.detail).toMatch(/JSON object/i);
      }
    }
  });

  test("fails with ValidationError when --data is a JSON null (line 50)", async () => {
    const captured: string[] = [];
    const exit = await runAdd({ name: "k", data: "null" }, captured);
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      const err = Option.getOrNull(Cause.findErrorOption(exit.cause));
      expect(err).toBeInstanceOf(ValidationError);
      if (err instanceof ValidationError) {
        expect(err.detail).toMatch(/JSON object/i);
      }
    }
  });

  test("fails with ValidationError when --data is an empty JSON object (lines 54-57)", async () => {
    const captured: string[] = [];
    const exit = await runAdd({ name: "k", data: "{}" }, captured);
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      const err = Option.getOrNull(Cause.findErrorOption(exit.cause));
      expect(err).toBeInstanceOf(ValidationError);
      if (err instanceof ValidationError) {
        expect(err.detail).toMatch(/non-empty/i);
      }
    }
  });
});

// ---------------------------------------------------------------------------
// resolveDataSource missing-data path (lines 114-119)
// ---------------------------------------------------------------------------

describe("resolveDataSource missing-data path", () => {
  test("fails with ValidationError when data flag is absent (lines 114-119)", async () => {
    const captured: string[] = [];
    // resolveDataSource fires before any network call at all, so the HTTP
    // responder is never consulted on this path.
    const exit = await runAdd({ name: "k", data: undefined }, captured);
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      const err = Option.getOrNull(Cause.findErrorOption(exit.cause));
      expect(err).toBeInstanceOf(ValidationError);
      if (err instanceof ValidationError) {
        expect(err.detail).toMatch(/missing|--data/i);
      }
    }
  });

  test("fails with ValidationError when data flag is empty string (lines 114-119)", async () => {
    const captured: string[] = [];
    const exit = await runAdd({ name: "k", data: "" }, captured);
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      const err = Option.getOrNull(Cause.findErrorOption(exit.cause));
      expect(err).toBeInstanceOf(ValidationError);
      if (err instanceof ValidationError) {
        expect(err.detail).toMatch(/missing|--data/i);
      }
    }
  });
});

// ---------------------------------------------------------------------------
// JSON-mode already-exists skip path (line 166)
// ---------------------------------------------------------------------------

describe("secretAddEffectFromFlags JSON-mode already-exists", () => {
  test("emits JSON skipped payload when the endpoint reports the name taken", async () => {
    const captured: string[] = [];
    const exit = await runAdd(
      { name: "k", data: '{"x":1}' },
      captured,
      true,
      () =>
        Effect.fail(
          new ServerError({
            detail: "Secret name already taken",
            suggestion: "verify the request payload and retry",
            code: "UZ-VAULT-005",
            status: 409,
            requestId: null,
          }),
        ),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    const found = captured.find((s) => s.includes("skipped"));
    expect(found).toBeDefined();
    const parsed = JSON.parse(found ?? "{}") as { status?: string; reason?: string };
    expect(parsed.status).toBe("skipped");
    expect(parsed.reason).toBe("already_exists");
  });

  test("emits JSON stored payload after posting a new secret", async () => {
    const captured: string[] = [];
    const requests: Array<{ path: string; method?: string }> = [];
    const exit = await runAdd(
      { name: "k", data: '{"x":1}' },
      captured,
      true,
      (input) => {
        requests.push(input);
        return Effect.succeed({});
      },
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    // One round-trip: the preflight read is gone, so a free name costs a
    // single POST and a taken one costs the same POST plus a 409.
    expect(requests.map((request) => request.method ?? "GET")).toEqual(["POST"]);
    const found = captured.find((s) => s.includes("stored"));
    expect(found).toBeDefined();
    const parsed = JSON.parse(found ?? "{}") as { status?: string; name?: string };
    expect(parsed).toEqual({ status: "stored", name: "k" });
  });
});

describe("secret --host, --kind, and --replace validation", () => {
  test("refuses giving both --host and a host field inside --data", async () => {
    const exit = await runAdd({ name: "k", host: "a.example", data: '{"token":"t","host":"b.example"}' }, []);
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      const err = Option.getOrNull(Cause.findErrorOption(exit.cause));
      expect(err).toBeInstanceOf(ValidationError);
      expect((err as ValidationError).detail).toMatch(/not both/i);
    }
  });

  test("refuses blank --host, blank --replace, and --replace on non-custom kinds", async () => {
    for (const flags of [
      { name: "k", host: "   ", data: '{"token":"t"}' },
      { name: "k", replace: "   ", data: '{"token":"t"}' },
      { name: "k", kind: "webhook_secret", replace: "old", data: '{"secret":"s"}' },
      { name: "k", provider: "anthropic", apiKey: "sk-1", model: "claude", host: "api.anthropic.com" },
      { name: "k", provider: "anthropic", apiKey: "sk-1", model: "claude", kind: "custom_secret" },
    ]) {
      const exit = await runAdd(flags, []);
      expect(Exit.isFailure(exit)).toBe(true);
    }
  });

  test("posts explicit --kind platform_key without replaces", async () => {
    const bodies: unknown[] = [];
    const http = Layer.succeed(HttpClient, {
      request: ((input: { body?: unknown }) => {
        bodies.push(input.body);
        return Effect.succeed({});
      }) as HttpClient["request"],
    });
    const exit = await Effect.runPromiseExit(
      secretAddEffectFromFlags({ name: "mail-smtp", kind: "platform_key", data: '{"token":"t"}' }).pipe(
        Effect.provide(makeConfigLayer(false)),
        Effect.provide(makeCredsLayer()),
        Effect.provide(http),
        Effect.provide(makeOutputLayer([])),
        Effect.provide(makeWsLayer(WS_ID)),
      ),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(bodies).toEqual([{ name: "mail-smtp", kind: "platform_key", data: { token: "t" } }]);
  });
});
