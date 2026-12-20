// Direct Effect-layer tests for logsEffectFromFlags. Reaches branches that
// the spawned-CLI path never lands: the invalid-id ValidationError inside
// requireFleetId, the cursor query-string append, and the JSON-mode early
// return. Each runs the exported handler against in-memory layers so the
// inner closures fire as callable units.

import { describe, test, expect } from "bun:test";
import { Cause, Effect, Exit, Layer, Option, Redacted } from "effect";

import { logsEffectFromFlags } from "../src/commands/fleet/logs.ts";
import { instantCell } from "../src/output/index.ts";
import { CliConfig } from "../src/services/config.ts";
import { HttpClient } from "../src/services/http-client.ts";
import { Output, OUTPUT_FORMAT, type OutputFormat } from "../src/services/output.ts";
import { outputDouble } from "./helpers-output-double.ts";
import { Workspaces } from "../src/services/workspaces.ts";
import { Credentials } from "../src/services/credentials.ts";
import { wsFleetTurnsPath } from "../src/lib/api-paths.ts";
import { ValidationError, type CliError } from "../src/errors/index.ts";

// A real uuidv7 (version nibble = 7) so validateRequiredId returns ok and the
// happy path proceeds; the invalid case below uses a deliberately malformed id.
const VALID_FLEET_ID = "0192a3b4-c5d6-7e8f-9012-345678901234";
const INVALID_FLEET_ID = "not-a-uuid";
const WORKSPACE_ID = "ws_linecov";
const CURSOR_TOKEN = "cur_abc123";
const STORED_TOKEN = "tok_stored";

test("logs uses an explicit page limit in the request", async () => {
  const httpSpy: HttpSpy = { requestedPath: null };
  const outSpy: OutputSpy = { jsonPayloads: [], infoLines: [] };
  const exit = await runWith(logsEffectFromFlags({ fleetId: VALID_FLEET_ID, limit: "41" }), {
    config: configLayer(false), output: outputLayer(outSpy), http: httpClientLayer(httpSpy, { items: [] }),
  });
  expect(Exit.isSuccess(exit)).toBe(true);
  expect(httpSpy.requestedPath).toContain("limit=41");
});

const configLayer = (jsonMode: boolean): Layer.Layer<CliConfig> =>
  Layer.succeed(CliConfig, {
    apiUrl: "https://api.test.local",
    dashboardUrl: "https://dash.test.local",
    accessToken: Option.none(),
    jsonMode,
    deviceAuth: false,
    telemetryPosthogKey: "phc_test",
    telemetryPosthogHost: "https://us.i.posthog.com",
  });

// Captures the printJson payload and every info() line so the JSON-mode and
// cursor branches can be asserted on real side effects, not line presence.
interface OutputSpy {
  readonly jsonPayloads: unknown[];
  readonly infoLines: string[];
}

const outputLayer = (
  spy: OutputSpy,
  format: OutputFormat = OUTPUT_FORMAT.text,
): Layer.Layer<Output> =>
  Layer.succeed(Output, {
    ...outputDouble(),
    format,
    info: (line: string) =>
      Effect.sync(() => {
        spy.infoLines.push(line);
      }),
    success: (_msg, data) =>
      Effect.sync(() => {
        if (format === OUTPUT_FORMAT.json) spy.jsonPayloads.push(data);
      }),
    printJson: (value: unknown) =>
      Effect.sync(() => {
        spy.jsonPayloads.push(value);
      }),
  });

// Records the request path so the cursor query-string can be asserted, and
// returns a fixed LogsResponse. A null path means "must not be called".
interface HttpSpy {
  requestedPath: string | null;
}

const httpClientLayer = (
  spy: HttpSpy,
  response: unknown,
): Layer.Layer<HttpClient> =>
  Layer.succeed(HttpClient, {
    request: (input) =>
      Effect.sync(() => {
        spy.requestedPath = input.path;
        return response as never;
      }),
  });

const dieingHttpLayer = (): Layer.Layer<HttpClient> =>
  Layer.succeed(HttpClient, {
    request: () => Effect.die("http.request should not be called"),
  });

const workspacesLayer = (): Layer.Layer<Workspaces> =>
  Layer.succeed(Workspaces, {
    load: Effect.succeed({ current_workspace_id: WORKSPACE_ID, items: [] }),
    save: () => Effect.void,
  });

const credentialsLayer = (): Layer.Layer<Credentials> =>
  Layer.succeed(Credentials, {
    getAccessToken: Effect.succeed(Option.some(Redacted.make(STORED_TOKEN))),
    snapshot: Effect.succeed({ accessToken: Option.some(Redacted.make(STORED_TOKEN)), refreshToken: Option.none(), expiresAt: null, issuer: null, clientId: null, savedAt: null, apiUrl: null }),
    saveAccessToken: () => Effect.void,
    clearAccessToken: Effect.void,
  });

const runWith = (
  effect: Effect.Effect<
    void,
    CliError,
    CliConfig | Output | HttpClient | Workspaces | Credentials
  >,
  layers: {
    readonly config: Layer.Layer<CliConfig>;
    readonly output: Layer.Layer<Output>;
    readonly http: Layer.Layer<HttpClient>;
  },
): Promise<Exit.Exit<void, CliError>> =>
  Effect.runPromiseExit(
    effect.pipe(
      Effect.provide(layers.config),
      Effect.provide(layers.output),
      Effect.provide(layers.http),
      Effect.provide(workspacesLayer()),
      Effect.provide(credentialsLayer()),
    ),
  );

describe("logsEffectFromFlags — id validation guard", () => {
  test("fails with ValidationError when fleetId is a malformed (non-uuidv7) id", async () => {
    const httpSpy: HttpSpy = { requestedPath: null };
    const outSpy: OutputSpy = { jsonPayloads: [], infoLines: [] };
    const exit = await runWith(
      logsEffectFromFlags({ fleetId: INVALID_FLEET_ID }),
      {
        config: configLayer(false),
        output: outputLayer(outSpy),
        http: dieingHttpLayer(),
      },
    );
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      const err = Option.getOrNull(Cause.findErrorOption(exit.cause));
      expect(err).toBeInstanceOf(ValidationError);
      if (err instanceof ValidationError) {
        expect(err.detail).toMatch(/invalid fleet_id/i);
        // The suggestion names the fix; asserting it differs from the detail is
        // what keeps the pre-M171 echo from coming back.
        expect(err.suggestion).toMatch(/usage: agentsfleet fleet logs --fleet <id>/);
        expect(err.suggestion).not.toBe(err.detail);
      }
    }
    // Guard fires before any network call.
    expect(httpSpy.requestedPath).toBeNull();
  });
});

describe("logsEffectFromFlags — JSON mode", () => {
  test("prints the raw response as JSON and returns early without an event stream", async () => {
    const httpSpy: HttpSpy = { requestedPath: null };
    const outSpy: OutputSpy = { jsonPayloads: [], infoLines: [] };
    const response = {
      items: [{ created_at: "2023-11-14T22:13:20Z", actor: "fleet", status: "done" }],
      next_cursor: "next_xyz",
    };
    const exit = await runWith(
      logsEffectFromFlags({ fleetId: VALID_FLEET_ID }),
      {
        config: configLayer(true),
        output: outputLayer(outSpy, OUTPUT_FORMAT.json),
        http: httpClientLayer(httpSpy, response),
      },
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    // printJson received the exact transport payload.
    expect(outSpy.jsonPayloads).toHaveLength(1);
    expect(outSpy.jsonPayloads[0]).toEqual(response);
    // Early return: no human-readable event-stream lines were emitted.
    expect(outSpy.infoLines).toHaveLength(0);
  });
});

describe("logsEffectFromFlags — cursor pagination", () => {
  test("appends a non-empty cursor to the events query string", async () => {
    const httpSpy: HttpSpy = { requestedPath: null };
    const outSpy: OutputSpy = { jsonPayloads: [], infoLines: [] };
    const exit = await runWith(
      logsEffectFromFlags({ fleetId: VALID_FLEET_ID, cursor: CURSOR_TOKEN }),
      {
        config: configLayer(false),
        output: outputLayer(outSpy),
        http: httpClientLayer(httpSpy, { items: [] }),
      },
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    const base = wsFleetTurnsPath(WORKSPACE_ID, VALID_FLEET_ID);
    expect(httpSpy.requestedPath).not.toBeNull();
    expect(httpSpy.requestedPath).toStartWith(`${base}?`);
    expect(httpSpy.requestedPath).toContain(`cursor=${CURSOR_TOKEN}`);
    expect(httpSpy.requestedPath).toContain("limit=20");
  });

  test("omits the cursor parameter when no cursor flag is supplied", async () => {
    const httpSpy: HttpSpy = { requestedPath: null };
    const outSpy: OutputSpy = { jsonPayloads: [], infoLines: [] };
    const exit = await runWith(
      logsEffectFromFlags({ fleetId: VALID_FLEET_ID }),
      {
        config: configLayer(false),
        output: outputLayer(outSpy),
        http: httpClientLayer(httpSpy, { items: [] }),
      },
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(httpSpy.requestedPath).not.toBeNull();
    expect(httpSpy.requestedPath).not.toContain("cursor=");
  });
});

const FALLBACK = "—";

describe("instantCell — malformed input never throws", () => {
  test("falls back to the em-dash literal for anything that is not an instant", () => {
    // Truthy-but-unparseable values used to throw `RangeError: Invalid time
    // value`, crashing the whole `logs` command.
    expect(() => instantCell("garbage")).not.toThrow();
    expect(instantCell("garbage")).toBe(FALLBACK);
    expect(instantCell("2025-13-01T00:00:00Z")).toBe(FALLBACK);
    expect(instantCell("2025-01-01")).toBe(FALLBACK);
  });

  test("refuses an epoch-millisecond number", () => {
    expect(instantCell(1735689600000)).toBe(FALLBACK);
    expect(instantCell(Number.NaN)).toBe(FALLBACK);
  });

  test("absent input renders the fallback literal, or the caller's own", () => {
    expect(instantCell(null)).toBe(FALLBACK);
    expect(instantCell(undefined)).toBe(FALLBACK);
    expect(instantCell("")).toBe(FALLBACK);
    expect(instantCell(null, "never")).toBe("never");
  });

  test("an instant renders exactly as the daemon wrote it", () => {
    expect(instantCell("2025-01-01T00:00:00Z")).toBe("2025-01-01T00:00:00Z");
    expect(instantCell("2025-01-01T00:00:00.25Z")).toBe("2025-01-01T00:00:00.25Z");
  });

  test("a malformed created_at does not crash the human-readable event stream", async () => {
    const httpSpy: HttpSpy = { requestedPath: null };
    const outSpy: OutputSpy = { jsonPayloads: [], infoLines: [] };
    const exit = await runWith(
      logsEffectFromFlags({ fleetId: VALID_FLEET_ID }),
      {
        config: configLayer(false),
        output: outputLayer(outSpy),
        http: httpClientLayer(httpSpy, {
          items: [{ created_at: "garbage", actor: "fleet", status: "done" }],
        }),
      },
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(outSpy.infoLines.some((line) => line.includes(FALLBACK))).toBe(true);
  });
});
