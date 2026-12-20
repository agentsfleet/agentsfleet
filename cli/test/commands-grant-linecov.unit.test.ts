// Line-coverage backfill for src/commands/grant/grant.ts. The two exported
// Effect builders (grantListEffectFromArgs / grantDeleteEffectFromArgs)
// are otherwise reached only through cli.ts in grant.integration.test.ts,
// whose happy-path table-render run never enters three inner branches:
//   - the requireValidId failure arm (an invalid uuid on `grant delete`),
//   - the `grant list` jsonMode print-and-return arm,
//   - the `grant list` empty-result info-and-return arm.
// These tests invoke each builder directly with in-memory layers and
// assert the observable effect (typed failure / captured print payload).

import { describe, expect, test } from "bun:test";
import { Effect, Exit, Layer, Option, Redacted } from "effect";
import {
  grantDeleteEffectFromArgs,
  grantListEffectFromArgs,
} from "../src/commands/grant/grant.ts";
import { CliConfig, type CliConfigShape } from "../src/services/config.ts";
import { Credentials } from "../src/services/credentials.ts";
import { HttpClient } from "../src/services/http-client.ts";
import {
  OUTPUT_FORMAT,
  Output,
  type OutputFormat,
  type OutputShape,
} from "../src/services/output.ts";
import { Workspaces } from "../src/services/workspaces.ts";
import { outputDouble } from "./helpers-output-double.ts";

const WS_ID = "01900000-0000-7000-8000-00000067e210";
const FLEET_ID = "01900000-0000-7000-8000-0000007670f7";
const BEARER = "pat_grant_test";
const NO_GRANTS_LINE = "no access grants found";

interface PrintCapture {
  json: unknown[];
  info: string[];
  success: string[];
}

// A no-op Output where the machine payload and the info lines append to a
// capture bag, so a test can assert which register ran and with what payload.
// Other output stays silent.
//
// `format` is the double's register now. The fork moved off CliConfig and onto
// this service, so a test that wants the json arm says so HERE — setting
// `jsonMode` on the config no longer reaches the renderer, which is the point:
// one service decides, and a double that lies about its register is the only
// way to get the two out of step.
const captureOutputLayer = (
  cap: PrintCapture,
  format: OutputFormat = OUTPUT_FORMAT.text,
): Layer.Layer<Output> =>
  Layer.succeed(
    Output,
    Output.of({
      ...outputDouble({format}),
      info: (msg) =>
        Effect.sync(() => {
          cap.info.push(msg);
        }),
      success: (msg, data) =>
        Effect.sync(() => {
          cap.success.push(msg);
          if (data !== undefined) cap.json.push(data);
        }),
      printJson: (payload) =>
        Effect.sync(() => {
          cap.json.push(payload);
        }),
    } satisfies OutputShape),
  );

// HttpClient stub that returns a fixed payload for any request — the
// builders only read `res.items`, so a typed cast suffices.
const httpReturning = (payload: unknown): Layer.Layer<HttpClient> =>
  Layer.succeed(HttpClient, {
    request: () => Effect.succeed(payload as never),
  });

const configLayer = (
  overrides: Partial<CliConfigShape> = {},
): Layer.Layer<CliConfig> =>
  Layer.succeed(
    CliConfig,
    CliConfig.of({
      apiUrl: "https://api.test.local",
      dashboardUrl: "https://dash.test.local",
      accessToken: Option.some(Redacted.make(BEARER)),
      jsonMode: false,
      deviceAuth: false,
      telemetryPosthogKey: "phc_test",
      telemetryPosthogHost: "https://us.i.posthog.com",
      ...overrides,
    }),
  );

// Credentials with no stored token — resolveAuthToken then falls back to
// the env token surfaced via CliConfig.accessToken above.
const credentialsLayer: Layer.Layer<Credentials> = Layer.succeed(Credentials, {
  getAccessToken: Effect.succeed(Option.none()),
  snapshot: Effect.succeed({ accessToken: Option.none(), refreshToken: Option.none(), expiresAt: null, issuer: null, clientId: null, savedAt: null, apiUrl: null }),
  saveAccessToken: () => Effect.void,
  clearAccessToken: Effect.void,
});

const workspacesLayer: Layer.Layer<Workspaces> = Layer.succeed(Workspaces, {
  load: Effect.succeed({ current_workspace_id: WS_ID, items: [] }),
  save: () => Effect.void,
});

const provideAll = <A, E>(
  eff: Effect.Effect<A, E, CliConfig | Credentials | HttpClient | Output | Workspaces>,
  layers: {
    config: Layer.Layer<CliConfig>;
    http: Layer.Layer<HttpClient>;
    output: Layer.Layer<Output>;
  },
): Effect.Effect<A, E> =>
  eff.pipe(
    Effect.provide(layers.config),
    Effect.provide(layers.http),
    Effect.provide(layers.output),
    Effect.provide(credentialsLayer),
    Effect.provide(workspacesLayer),
  );

describe("grantListEffectFromArgs json + empty branches", () => {
  test("jsonMode prints the raw response and skips the table render", async () => {
    const cap: PrintCapture = { json: [], info: [], success: [] };
    const body = {
      items: [{ id: "g1", kind: "integration", name: "github", status: "approved" }],
    };
    const exit = await Effect.runPromiseExit(
      provideAll(grantListEffectFromArgs(undefined, FLEET_ID), {
        config: configLayer({ jsonMode: true }),
        http: httpReturning(body),
        output: captureOutputLayer(cap, OUTPUT_FORMAT.json),
      }),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    // jsonMode arm fired: printJson saw the whole response, info untouched.
    expect(cap.json).toHaveLength(1);
    expect(cap.json[0]).toEqual(body);
    expect(cap.info).toHaveLength(0);
  });

  test("empty grant list (no jsonMode) emits the no-grants info line", async () => {
    const cap: PrintCapture = { json: [], info: [], success: [] };
    const exit = await Effect.runPromiseExit(
      provideAll(grantListEffectFromArgs(FLEET_ID, undefined), {
        config: configLayer({ jsonMode: false }),
        http: httpReturning({ items: [] }),
        output: captureOutputLayer(cap),
      }),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    // empty arm fired: info carries the no-grants line, no table, no json.
    expect(cap.info).toEqual([NO_GRANTS_LINE]);
    expect(cap.json).toHaveLength(0);
  });

  test("missing items field is treated as an empty list", async () => {
    const cap: PrintCapture = { json: [], info: [], success: [] };
    const exit = await Effect.runPromiseExit(
      provideAll(grantListEffectFromArgs(FLEET_ID, undefined), {
        config: configLayer({ jsonMode: false }),
        http: httpReturning({}),
        output: captureOutputLayer(cap),
      }),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(cap.info).toEqual([NO_GRANTS_LINE]);
  });
});

describe("grantDeleteEffectFromArgs id validation branch", () => {
  test("a malformed fleet id fails with ValidationError carrying the uuidv7 hint", async () => {
    const cap: PrintCapture = { json: [], info: [], success: [] };
    const exit = await Effect.runPromiseExit(
      provideAll(grantDeleteEffectFromArgs("not-a-uuid", FLEET_ID), {
        config: configLayer(),
        http: httpReturning({}),
        output: captureOutputLayer(cap),
      }),
    );
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      // The failure is the typed ValidationError minted by requireValidId.
      const text = String(exit.cause);
      expect(text).toContain("ValidationError");
      expect(text).toContain("invalid fleet_id");
      expect(text).toContain("pass a valid uuidv7");
    }
  });

  test("a valid fleet id but malformed grant id also fails validation", async () => {
    const cap: PrintCapture = { json: [], info: [], success: [] };
    const exit = await Effect.runPromiseExit(
      provideAll(grantDeleteEffectFromArgs(FLEET_ID, "bad-grant"), {
        config: configLayer(),
        http: httpReturning({}),
        output: captureOutputLayer(cap),
      }),
    );
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      const text = String(exit.cause);
      expect(text).toContain("ValidationError");
      // The field is `id`, not `grant_id`: §2 gave grants one identity column
      // named `id` with no alias, and `GRANT_ID_FIELD` follows the column.
      expect(text).toContain("invalid id");
      expect(text).toContain("pass a valid uuidv7");
    }
  });
});

describe("grantDeleteEffectFromArgs JSON mode", () => {
  test("prints a deleted payload and skips the human success line", async () => {
    const cap: PrintCapture = { json: [], info: [], success: [] };
    const exit = await Effect.runPromiseExit(
      provideAll(grantDeleteEffectFromArgs(FLEET_ID, FLEET_ID), {
        config: configLayer({ jsonMode: true }),
        http: httpReturning({}),
        output: captureOutputLayer(cap),
      }),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(cap.json).toEqual([{ deleted: true, id: FLEET_ID }]);
    expect(cap.info).toEqual([]);
  });

  test("revoke prints from the fleet's next run", async () => {
    const cap: PrintCapture = { json: [], info: [], success: [] };
    const exit = await Effect.runPromiseExit(
      provideAll(grantDeleteEffectFromArgs(FLEET_ID, FLEET_ID), {
        config: configLayer({ jsonMode: false }),
        http: httpReturning({}),
        output: captureOutputLayer(cap),
      }),
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(cap.success[0]).toContain("from the fleet's next run");
    expect(cap.success[0]).toContain("a run in progress keeps what it was issued");
  });
});
