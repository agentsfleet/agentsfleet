import { AGE_KEY, ago, entityColumns } from "../src/output/index.ts";
// Shared Effect stub layers + runner for command Effect unit tests
// (the helpers-cli-state.ts pattern). Stubs sit at system boundaries only:
// HttpClient (network), Workspaces/Credentials (disk), Output (streams).

import { Cause, Effect, Exit, Layer, Option, Redacted } from "effect";

import { CliConfig, type CliConfigShape } from "../src/services/config.ts";
import { HttpClient, type HttpRequestInput } from "../src/services/http-client.ts";
import { Output, OUTPUT_FORMAT, type OutputFormat } from "../src/services/output.ts";
import { outputDouble } from "./helpers-output-double.ts";
import { Workspaces } from "../src/services/workspaces.ts";
import { Credentials } from "../src/services/credentials.ts";
import type { CliError, NetworkError, ServerError } from "../src/errors/index.ts";

export const MEMORY_TEST_WS_ID = "01900000-0000-7000-8000-0000005e4e71";

export interface CapturedOutput {
  infos: string[];
  successes: string[];
  stderr: string[];
  sections: string[];
  keyValues: Array<Record<string, unknown>>;
  jsons: unknown[];
  tables: Array<{ columns: ReadonlyArray<{ key: string; label: string }>; rows: ReadonlyArray<Record<string, unknown>> }>;
}

export const newCapture = (): CapturedOutput => ({
  infos: [],
  successes: [],
  stderr: [],
  sections: [],
  keyValues: [],
  jsons: [],
  tables: [],
});

export const configLayer = (
  jsonMode: boolean,
  overrides: Partial<CliConfigShape> = {},
): Layer.Layer<CliConfig> =>
  Layer.succeed(CliConfig, {
    apiUrl: "https://api.test.local",
    dashboardUrl: "https://dash.test.local",
    accessToken: Option.some(Redacted.make("tok_unit")),
    jsonMode,
    deviceAuth: false,
    telemetryPosthogKey: "phc_test",
    telemetryPosthogHost: "https://us.i.posthog.com",
    ...overrides,
  });

export const outputLayer = (
  cap: CapturedOutput,
  format: OutputFormat = OUTPUT_FORMAT.text,
): Layer.Layer<Output> =>
  Layer.succeed(Output, {
    ...outputDouble({ format }),
    format,
    info: (msg) => Effect.sync(() => { cap.infos.push(msg); }),
    success: (msg, data) =>
      Effect.sync(() => {
        cap.successes.push(msg);
        if (format === OUTPUT_FORMAT.json) cap.jsons.push(data);
      }),
    warn: (msg) => Effect.sync(() => { cap.stderr.push(`warn: ${msg}`); }),
    error: (msg) => Effect.sync(() => { cap.stderr.push(`error: ${msg}`); }),
    printJson: (payload) => Effect.sync(() => { cap.jsons.push(payload); }),
    printJsonErr: (payload) => Effect.sync(() => { cap.stderr.push(JSON.stringify(payload)); }),
    printKeyValue: (record) => Effect.sync(() => { cap.keyValues.push(record); }),
    printSection: (title) => Effect.sync(() => { cap.sections.push(title); }),
    printTable: (columns, rows) => Effect.sync(() => { cap.tables.push({ columns, rows }); }),
    printEntityTable: (spec, rows) => Effect.sync(() => { cap.tables.push({ columns: entityColumns(spec), rows: rows.map((r) => ({ ...r, [AGE_KEY]: ago(r[spec.ageKey ?? AGE_KEY]) })) }); }),
  });

export const httpLayerReturning = (envelope: unknown, paths: string[] = []): Layer.Layer<HttpClient> =>
  Layer.succeed(HttpClient, {
    request: <T,>(input: HttpRequestInput): Effect.Effect<T, NetworkError | ServerError> => {
      paths.push(input.path);
      return Effect.succeed(envelope as T);
    },
  });

export const httpLayerFailing = (err: NetworkError | ServerError): Layer.Layer<HttpClient> =>
  Layer.succeed(HttpClient, {
    request: () => Effect.fail(err),
  });

export const workspacesLayer = (wsId: string | null = MEMORY_TEST_WS_ID): Layer.Layer<Workspaces> =>
  Layer.succeed(Workspaces, {
    load: Effect.succeed({ current_workspace_id: wsId, items: [] }),
    save: () => Effect.die("save should not be called"),
  });

export const credentialsLayer = (token: string | null = null): Layer.Layer<Credentials> => {
  const accessToken = token === null ? Option.none() : Option.some(Redacted.make(token));
  return Layer.succeed(Credentials, {
    getAccessToken: Effect.succeed(accessToken),
    snapshot: Effect.succeed({
      accessToken,
      refreshToken: Option.none(),
      expiresAt: null,
      issuer: null,
      clientId: null,
      savedAt: null,
      apiUrl: null,
    }),
    saveAccessToken: () => Effect.die("should not be called"),
    clearAccessToken: Effect.die("should not be called"),
  });
};

export interface RunOptions {
  jsonMode?: boolean | undefined;
  http: Layer.Layer<HttpClient>;
  cap: CapturedOutput;
  config?: Layer.Layer<CliConfig> | undefined;
  workspaces?: Layer.Layer<Workspaces> | undefined;
  credentials?: Layer.Layer<Credentials> | undefined;
}

export const runWith = <A, E extends CliError>(
  effect: Effect.Effect<A, E, CliConfig | Output | HttpClient | Workspaces | Credentials>,
  opts: RunOptions,
): Promise<Exit.Exit<A, E>> =>
  Effect.runPromiseExit(
    effect.pipe(
      Effect.provide(opts.config ?? configLayer(opts.jsonMode ?? false)),
      Effect.provide(
        outputLayer(
          opts.cap,
          opts.jsonMode === true ? OUTPUT_FORMAT.json : OUTPUT_FORMAT.text,
        ),
      ),
      Effect.provide(opts.http),
      Effect.provide(opts.workspaces ?? workspacesLayer()),
      Effect.provide(opts.credentials ?? credentialsLayer()),
    ),
  );

export const failureOf = <A, E extends CliError>(exit: Exit.Exit<A, E>): E | null => {
  if (!Exit.isFailure(exit)) return null;
  return Option.getOrNull(Cause.findErrorOption(exit.cause));
};
