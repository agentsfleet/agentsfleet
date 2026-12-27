// Branch coverage for `loginEffect` on the OAuth 2.0 PKCE + RFC 8628 surface.

import { describe, expect, test } from "bun:test";
import { Effect, Exit, Layer, Option, Redacted } from "effect";
import { loginEffect } from "../src/commands/auth/login.ts";
import { rollbackOnIdentityFailure } from "../src/commands/auth/login-identity-rollback.ts";
import { AUTH_CLI_CONFIG_PATH, TENANT_WORKSPACES_PATH, USERS_ME_PATH } from "../src/lib/api-paths.ts";
import { Browser } from "../src/services/browser.service.ts";
import { Credentials } from "../src/services/credentials.ts";
import { HttpClient, type HttpRequestInput } from "../src/services/http-client.ts";
import {
  AuthError,
  InterruptedError,
  MeValidationError,
  NetworkError,
  ServerError,
  SessionAbortedError,
  type CliError,
} from "../src/errors/index.ts";
import {
  DEFAULT_FLAGS,
  OAUTH_APP_URL,
  OAUTH_CLIENT_ID,
  OAUTH_ISSUER,
  makeRec,
  outputLayer,
  inputAlwaysEmpty,
  stdinPiped,
  stdinTty,
  workspacesLayer,
  analyticsLayer,
  makeConfig,
  configLayer,
  telemetryLayer,
  noNetworkHttp,
  cliConfigHttp,
  failingHttp,
  provideAll,
  failureValue,
} from "./helpers-login-effect.ts";
import { FIXTURE_CREDENTIAL } from "./helpers-cli-state.ts";

describe("loginEffect — pre-flight aborts", () => {
  test("D20: existing creds + --no-input + no --force aborts as InterruptedError", async () => {
    const rec = makeRec();
    const exit = await Effect.runPromiseExit(
      provideAll(
        rec,
        noNetworkHttp,
        Option.some(Redacted.make("preexisting-token")),
      )(loginEffect({ ...DEFAULT_FLAGS, force: false })),
    );
    expect(failureValue(exit)).toBeInstanceOf(InterruptedError);
  });

  test("non-TTY stdin + existing credential + no --force aborts loudly", async () => {
    const rec = makeRec();
    const exit = await Effect.runPromiseExit(
      provideAll(
        rec,
        noNetworkHttp,
        Option.some(Redacted.make("preexisting-token")),
        configLayer,
        stdinPiped("piped-token-not-a-prompt-answer\n"),
      )(loginEffect({ ...DEFAULT_FLAGS, force: false, noInput: false })),
    );
    expect(failureValue(exit)).toBeInstanceOf(InterruptedError);
  });
});

describe("loginEffect — transport error remapping", () => {
  test("GET /v1/auth/cli-config ServerError → AuthError (exit 1)", async () => {
    const rec = makeRec();
    const exit = await Effect.runPromiseExit(
      provideAll(
        rec,
        failingHttp(() =>
          Effect.fail(
            new ServerError({
              detail: "server down",
              suggestion: "try later",
              code: "UZ-INTERNAL-001",
              status: 503,
              requestId: null,
            }),
          ),
        ),
      )(loginEffect({ ...DEFAULT_FLAGS, force: true })),
    );
    expect(failureValue(exit)).toBeInstanceOf(AuthError);
  });

  test("GET /v1/auth/cli-config NetworkError → AuthError with retry suggestion", async () => {
    const rec = makeRec();
    const exit = await Effect.runPromiseExit(
      provideAll(
        rec,
        failingHttp(() =>
          Effect.fail(
            new NetworkError({
              detail: "fetch failed",
              suggestion: "check network",
              url: "https://api.test.local/v1/auth/cli-config",
            }),
          ),
        ),
      )(loginEffect({ ...DEFAULT_FLAGS, force: true })),
    );
    const fail = failureValue(exit) as AuthError | null;
    expect(fail).toBeInstanceOf(AuthError);
    expect(fail?.code).toBe("NETWORK_UNREACHABLE");
  });
});

describe("loginEffect — browser PKCE and device grant outcomes", () => {
  test("deviceAuth:false opens the PKCE authorize URL and handles browser denial", async () => {
    const rec = makeRec();
    const exit = await Effect.runPromiseExit(
      provideAll(rec, cliConfigHttp, Option.none(), makeConfig())(
        loginEffect({ ...DEFAULT_FLAGS, deviceAuth: false, force: true }),
      ),
    );
    expect(failureValue(exit)).toBeInstanceOf(SessionAbortedError);
    expect(failureValue(exit)?.detail).toBe("login was denied in your browser");
    expect(rec.stdout.some((line) => line.includes("/oauth/authorize?"))).toBe(true);
    expect(rec.stdout.some((line) => line.includes(`client_id=${OAUTH_CLIENT_ID}`))).toBe(true);
    expect(rec.stdout.some((line) => line.includes("code_challenge_method=S256"))).toBe(true);
    expect(rec.stdout.some((l) => l.includes("browser: opened"))).toBe(true);
  });

  test("--device-auth uses RFC 8628 device grant pointing at <app_url>/oauth/device", async () => {
    const rec = makeRec();
    const exit = await Effect.runPromiseExit(
      provideAll(rec, cliConfigHttp, Option.none(), makeConfig())(
        loginEffect({ ...DEFAULT_FLAGS, deviceAuth: true, force: true }),
      ),
    );
    expect(failureValue(exit)).toBeInstanceOf(SessionAbortedError);
    expect(rec.stdout.join("")).not.toContain("/oauth/authorize?");
    expect(rec.stdout.some((l) => l.includes(`${OAUTH_APP_URL}/oauth/device?user_code=BRCH-CODE`))).toBe(true);
  });
});

describe("loginEffect — a terminal is required", () => {
  const recordingBrowser = (): { readonly layer: Layer.Layer<Browser>; readonly opens: () => number } => {
    let opens = 0;
    return {
      layer: Layer.succeed(Browser, {
        open: () =>
          Effect.sync(() => {
            opens += 1;
            return true;
          }),
      }),
      opens: () => opens,
    };
  };

  const recordingCreds = (): {
    readonly layer: Layer.Layer<Credentials>;
    readonly saves: () => number;
  } => {
    const state = { token: Option.none<Redacted.Redacted<string>>(), saves: 0 };
    return {
      layer: Layer.succeed(Credentials, {
        getAccessToken: Effect.sync(() => state.token),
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
            state.token = Option.some(input.token);
            state.saves += 1;
          }),
        clearAccessToken: Effect.sync(() => {
          state.token = Option.none();
        }),
      }),
      saves: () => state.saves,
    };
  };

  const nonTty = async (piped: string) => {
    const rec = makeRec();
    const browser = recordingBrowser();
    const creds = recordingCreds();
    const exit = await Effect.runPromiseExit(
      loginEffect({ ...DEFAULT_FLAGS, deviceAuth: false, force: true }).pipe(
        Effect.provide(noNetworkHttp),
        Effect.provide(inputAlwaysEmpty),
        Effect.provide(outputLayer(rec)),
        Effect.provide(creds.layer),
        Effect.provide(browser.layer),
        Effect.provide(workspacesLayer),
        Effect.provide(analyticsLayer),
        Effect.provide(configLayer),
        Effect.provide(telemetryLayer),
        Effect.provide(stdinPiped(piped)),
      ) as Effect.Effect<void, CliError, never>,
    );
    return { exit, browser, creds };
  };

  test("a non-TTY login fails fast and names AGENTSFLEET_API_KEY", async () => {
    const { exit, browser, creds } = await nonTty("");
    const failure = failureValue(exit);
    expect(failure).toBeInstanceOf(InterruptedError);
    expect((failure as InstanceType<typeof InterruptedError>).suggestion).toContain(
      "AGENTSFLEET_API_KEY",
    );
    expect(browser.opens()).toBe(0);
    expect(creds.saves()).toBe(0);
  });

  test("a piped value is not read as a credential", async () => {
    const { exit, browser, creds } = await nonTty("  ak_piped_value\n");
    expect(failureValue(exit)).toBeInstanceOf(InterruptedError);
    expect(creds.saves()).toBe(0);
    expect(browser.opens()).toBe(0);
  });

  test("--device-auth works in a non-TTY (headless/SSH/subshell) stdin", async () => {
    const rec = makeRec();
    const exit = await Effect.runPromiseExit(
      provideAll(rec, cliConfigHttp, Option.none(), makeConfig(), stdinPiped(""))(
        loginEffect({ deviceAuth: true, noInput: false, force: false }),
      ),
    );
    expect(failureValue(exit)).toBeInstanceOf(SessionAbortedError);
    expect(rec.stdout.some((l) => l.includes(`${OAUTH_APP_URL}/oauth/device?user_code=BRCH-CODE`))).toBe(true);
  });
});

describe("loginEffect & rollbackOnIdentityFailure — refresh lock serialization", () => {
  const lockedCredsLayer = (events: string[]): Layer.Layer<Credentials> =>
    Layer.succeed(Credentials, {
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
      saveAccessToken: () => Effect.sync(() => void events.push("save")),
      clearAccessToken: Effect.sync(() => void events.push("clear")),
      withRefreshLock: (effect) =>
        Effect.sync(() => void events.push("lock:enter")).pipe(
          Effect.andThen(effect),
          Effect.tap(() => Effect.sync(() => void events.push("lock:exit"))),
        ),
    });

  const okDeviceFetch = async (url: string | URL | Request): Promise<Response> => {
    const target = typeof url === "string" ? url : url instanceof URL ? url.toString() : url.url;
    const body = target.endsWith("/oauth/device_authorization")
      ? {
          device_code: "dev_lock",
          user_code: "LOCK-1234",
          verification_uri: `${OAUTH_APP_URL}/oauth/device`,
          expires_in: 60,
          interval: 1,
        }
      : { id_token: FIXTURE_CREDENTIAL, refresh_token: "rt_lock", expires_in: 3600 };
    return new Response(JSON.stringify(body), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
  };

  const okLoginHttp = Layer.succeed(HttpClient, {
    request: <T>(input: HttpRequestInput): Effect.Effect<T, NetworkError | ServerError> => {
      const pathname = input.path.split("?")[0] ?? input.path;
      const responses: Record<string, unknown> = {
        [AUTH_CLI_CONFIG_PATH]: { issuer: OAUTH_ISSUER, client_id: OAUTH_CLIENT_ID, app_url: OAUTH_APP_URL },
        [USERS_ME_PATH]: {
          user_id: "usr_1",
          email: "a@example.com",
          display_name: "Ada",
          tenant_id: "ten_1",
          tenant_name: "Acme",
          credential: "session",
          scopes: [],
        },
        [TENANT_WORKSPACES_PATH]: { tenant_id: "ten_1", items: [], total: null, next_cursor: null },
      };
      return pathname in responses
        ? Effect.succeed(responses[pathname] as T)
        : Effect.die(`unexpected ${input.path}`);
    },
  });

  test("loginEffect acquires withRefreshLock around saveAccessToken", async () => {
    const events: string[] = [];
    const rec = makeRec();
    const exit = await Effect.runPromiseExit(
      loginEffect({ ...DEFAULT_FLAGS, deviceAuth: true, force: true }).pipe(
        Effect.provide(okLoginHttp),
        Effect.provide(inputAlwaysEmpty),
        Effect.provide(outputLayer(rec)),
        Effect.provide(lockedCredsLayer(events)),
        Effect.provide(Layer.succeed(Browser, { open: () => Effect.succeed(false) })),
        Effect.provide(workspacesLayer),
        Effect.provide(analyticsLayer),
        Effect.provide(makeConfig({ fetchImpl: okDeviceFetch })),
        Effect.provide(telemetryLayer),
        Effect.provide(stdinTty),
      ) as Effect.Effect<void, CliError, never>,
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(rec.stderr).toEqual([]);
    expect(events).toEqual(["lock:enter", "save", "lock:exit"]);
  });

  test("rollbackOnIdentityFailure acquires withRefreshLock around clearAccessToken", async () => {
    const events: string[] = [];
    const exit = await Effect.runPromiseExit(
      rollbackOnIdentityFailure(
        new NetworkError({
          detail: "me failed",
          suggestion: "retry",
          url: "https://api.test.local/v1/users/me",
        }),
      ).pipe(Effect.provide(lockedCredsLayer(events))),
    );
    const err = failureValue(exit);
    expect(err).toBeInstanceOf(MeValidationError);
    if (err instanceof MeValidationError) {
      expect(err.detail).toBe("credential saved but failed validation");
      expect(err.suggestion).toBe("try `agentsfleet login` again");
      expect(err.requestId).toBeNull();
    }
    expect(events).toEqual(["lock:enter", "clear", "lock:exit"]);
  });
});
