// Shared fixtures and doubles for the loginEffect suites.

import type { LoginFlags } from "../src/commands/auth/login.ts";
import type { CliError } from "../src/errors/index.ts";
import type { FetchImpl } from "../src/lib/http.ts";
import type { HttpRequestInput } from "../src/services/http-client.ts";

import { Cause, Effect, Exit, Layer, Option, Redacted } from "effect";
import { loginEffect } from "../src/commands/auth/login.ts";
import { AUTH_CLI_CONFIG_PATH } from "../src/lib/api-paths.ts";
import { Analytics } from "../src/services/telemetry/analytics.service.ts";
import { Browser } from "../src/services/browser.service.ts";
import { CliConfig } from "../src/services/config.ts";
import { Credentials } from "../src/services/credentials.ts";
import { HttpClient } from "../src/services/http-client.ts";
import { Input } from "../src/services/input.ts";
import { Output } from "../src/services/output.ts";
import { outputDouble } from "./helpers-output-double.ts";
import { Stdin } from "../src/services/stdin.ts";
import {
  TelemetryRuntime,
  telemetryRuntimeFromValuesLayer,
} from "../src/services/telemetry/runtime.service.ts";
import { Workspaces } from "../src/services/workspaces.ts";
import { NetworkError, ServerError } from "../src/errors/index.ts";

export const OAUTH_ISSUER = "https://clerk.branch-test.local";
export const OAUTH_CLIENT_ID = "cli_client_branch_test";
export const OAUTH_APP_URL = "https://app.branch-test.local";

export const DEFAULT_FLAGS: LoginFlags = {
  deviceAuth: true,
  noInput: true,
  force: false,
};

export interface Rec {
  readonly stdout: string[];
  readonly stderr: string[];
}

export const makeRec = (): Rec => ({ stdout: [], stderr: [] });

export const outputLayer = (rec: Rec): Layer.Layer<Output> =>
  Layer.succeed(Output, {
    ...outputDouble(),
    intro: (msg) => Effect.sync(() => rec.stdout.push(msg)),
    info: (msg) => Effect.sync(() => rec.stdout.push(msg)),
    success: (msg) => Effect.sync(() => rec.stdout.push(`ok: ${msg}`)),
    warn: (msg) => Effect.sync(() => rec.stderr.push(`warn: ${msg}`)),
    error: (msg) => Effect.sync(() => rec.stderr.push(`error: ${msg}`)),
    outro: (msg) => Effect.sync(() => rec.stdout.push(msg)),
    printJson: (payload) => Effect.sync(() => rec.stdout.push(JSON.stringify(payload))),
    printJsonErr: (payload) => Effect.sync(() => rec.stderr.push(JSON.stringify(payload))),
    printKeyValue: (record) =>
      Effect.sync(() => {
        for (const [k, v] of Object.entries(record)) rec.stdout.push(`  ${k}: ${v}`);
      }),
    printSection: (title) => Effect.sync(() => rec.stdout.push(`# ${title}`)),
  });

export const inputAlwaysEmpty: Layer.Layer<Input> = Layer.succeed(Input, {
  readLine: () => Effect.sync(() => ""),
});

export const stdinTty: Layer.Layer<Stdin> = Layer.succeed(Stdin, {
  isTTY: true,
  readAll: () => Effect.die("Unexpected piped input"),
});
export const stdinPiped = (text: string): Layer.Layer<Stdin> =>
  Layer.succeed(Stdin, { isTTY: false, readAll: () => Effect.succeed(text) });

export const credentialsLayer = (
  initial: Option.Option<Redacted.Redacted<string>>,
): Layer.Layer<Credentials> => {
  const state: { token: Option.Option<Redacted.Redacted<string>> } = { token: initial };
  return Layer.succeed(Credentials, {
    getAccessToken: Effect.sync(() => state.token),
    snapshot: Effect.sync(() => ({
      accessToken: state.token,
      refreshToken: Option.none(),
      expiresAt: null,
      issuer: null,
      clientId: null,
      savedAt: null,
      apiUrl: null,
    })),
    saveAccessToken: (input) =>
      Effect.sync(() => {
        state.token = Option.some(input.token);
      }),
    clearAccessToken: Effect.sync(() => {
      state.token = Option.none();
    }),
  });
};

export const browserLayer: Layer.Layer<Browser> = Layer.succeed(Browser, {
  open: (authorizeUrl) =>
    Effect.promise(async () => {
      const url = new URL(authorizeUrl);
      const redirectUri = url.searchParams.get("redirect_uri");
      const state = url.searchParams.get("state");
      if (!redirectUri || !state) return false;
      const callback = new URL(redirectUri);
      callback.searchParams.set("error", "access_denied");
      callback.searchParams.set("state", state);
      await fetch(callback.toString(), { method: "GET" });
      return true;
    }),
});

export const workspacesLayer: Layer.Layer<Workspaces> = Layer.succeed(Workspaces, {
  load: Effect.succeed({ current_workspace_id: null, items: [] }),
  save: () => Effect.void,
});

export const analyticsLayer: Layer.Layer<Analytics> = Layer.succeed(Analytics, {
  capture: () => Effect.void,
  identify: () => Effect.void,
  alias: () => Effect.void,
  groupIdentify: () => Effect.void,
});

export const deniedDeviceFetch: FetchImpl = async (url: string | URL | Request) => {
  const target = typeof url === "string" ? url : url instanceof URL ? url.toString() : url.url;
  if (target.endsWith("/oauth/device_authorization")) {
    return new Response(
      JSON.stringify({
        device_code: "dev_code_branch",
        user_code: "BRCH-CODE",
        verification_uri: `${OAUTH_APP_URL}/oauth/device`,
        expires_in: 60,
        interval: 1,
      }),
      { status: 200, headers: { "Content-Type": "application/json" } },
    );
  }
  return new Response(JSON.stringify({ error: "access_denied" }), {
    status: 400,
    headers: { "Content-Type": "application/json" },
  });
};

export const makeConfig = (
  over: Partial<{ jsonMode: boolean; deviceAuth: boolean; fetchImpl: FetchImpl }> = {},
): Layer.Layer<CliConfig> =>
  Layer.succeed(CliConfig, {
    apiUrl: "https://api.test.local",
    dashboardUrl: OAUTH_APP_URL,
    accessToken: Option.none(),
    jsonMode: false,
    deviceAuth: true,
    fetchImpl: deniedDeviceFetch,
    telemetryPosthogKey: "phc_test",
    telemetryPosthogHost: "https://us.i.posthog.com",
    ...over,
  });

export const configLayer: Layer.Layer<CliConfig> = makeConfig();

export const telemetryLayer: Layer.Layer<TelemetryRuntime> = telemetryRuntimeFromValuesLayer({
  configDir: "/tmp/login-branch",
  tracesDir: "/tmp/login-branch/traces",
  consent: "granted",
  showDebug: false,
  deviceId: "dev_test",
  sessionId: "telem_test",
  isFirstRun: false,
  isTty: false,
  isCi: true,
  os: "test",
  arch: "test",
  cliVersion: "0.0.0",
});

export const noNetworkHttp: Layer.Layer<HttpClient> = Layer.succeed(HttpClient, {
  request: (input: HttpRequestInput) =>
    Effect.die(`http should not be reached — saw ${input.method ?? "GET"} ${input.path}`),
});

export const cliConfigHttp: Layer.Layer<HttpClient> = Layer.succeed(HttpClient, {
  request: <T>(input: HttpRequestInput): Effect.Effect<T, NetworkError | ServerError> => {
    const { path, method = "GET" } = input;
    if (method === "GET" && path === AUTH_CLI_CONFIG_PATH) {
      return Effect.succeed({
        issuer: OAUTH_ISSUER,
        client_id: OAUTH_CLIENT_ID,
        app_url: OAUTH_APP_URL,
      } as T);
    }
    return Effect.die(`unexpected ${method} ${path}`);
  },
});

export const failingHttp = (
  responder: () => Effect.Effect<unknown, NetworkError | ServerError>,
): Layer.Layer<HttpClient> =>
  Layer.succeed(HttpClient, {
    request: <T>(input: HttpRequestInput): Effect.Effect<T, NetworkError | ServerError> => {
      if ((input.method ?? "GET") === "GET" && input.path === AUTH_CLI_CONFIG_PATH) {
        return responder() as Effect.Effect<T, NetworkError | ServerError>;
      }
      return Effect.die(`unexpected ${input.method ?? "GET"} ${input.path}`);
    },
  });

export const provideAll = (
  rec: Rec,
  http: Layer.Layer<HttpClient>,
  fileToken: Option.Option<Redacted.Redacted<string>> = Option.none(),
  config: Layer.Layer<CliConfig> = configLayer,
  stdin: Layer.Layer<Stdin> = stdinTty,
) =>
  (e: ReturnType<typeof loginEffect>) =>
    e.pipe(
      Effect.provide(http),
      Effect.provide(inputAlwaysEmpty),
      Effect.provide(outputLayer(rec)),
      Effect.provide(credentialsLayer(fileToken)),
      Effect.provide(browserLayer),
      Effect.provide(workspacesLayer),
      Effect.provide(analyticsLayer),
      Effect.provide(config),
      Effect.provide(telemetryLayer),
      Effect.provide(stdin),
    ) as Effect.Effect<void, CliError, never>;

export const failureValue = <T>(exit: Exit.Exit<T, CliError>): CliError | null => {
  if (!Exit.isFailure(exit)) return null;
  return Option.getOrNull(Cause.findErrorOption(exit.cause));
};
