// Standard OAuth 2.0 PKCE browser login (default) and RFC 8628 Device
// Authorization Grant (`--device-auth`), persisting Clerk's OIDC `id_token` and
// rotating `refresh_token` directly in `credentials.json` (`0600`).

import { Effect, Redacted } from "effect";
import { Analytics } from "../../services/telemetry/analytics.service.ts";
import { TelemetryRuntime } from "../../services/telemetry/runtime.service.ts";
import { Browser } from "../../services/browser.service.ts";
import { CliConfig } from "../../services/config.ts";
import { API_KEY_ENV } from "../../constants/env.ts";
import { Credentials, runWithRefreshLock } from "../../services/credentials.ts";
import { HttpClient } from "../../services/http-client.ts";
import { Input } from "../../services/input.ts";
import { OUTPUT_FORMAT, Output } from "../../services/output.ts";
import { Stdin } from "../../services/stdin.ts";
import { Workspaces } from "../../services/workspaces.ts";
import {
  AuthError,
  CLI_ERROR_TAG,
  InterruptedError,
  type CliError,
} from "../../errors/index.ts";
import { idempotencyCheck } from "./login-idempotency.ts";
import {
  fetchCliOAuthConfig,
  type CliOAuthConfig,
  type OAuthTokens,
} from "./login-oauth.ts";
import { discoverOidcEndpoints } from "./login-oauth-discovery.ts";
import {
  deviceVerificationUrl,
  pollDeviceToken,
  startDeviceAuthorization,
} from "./login-oauth-device.ts";
import {
  captureLoginCompleted,
  hydrateWorkspacesAfterLogin,
  withSigintAbort,
} from "./login-helpers.ts";
import { rollbackOnIdentityFailure } from "./login-identity-rollback.ts";
import { browserLogin } from "./login-browser-flow.ts";
import { readIdentity, type CallerIdentity } from "../../lib/me-ping.ts";

export interface LoginFlags {
  readonly deviceAuth: boolean;
  readonly noInput: boolean;
  readonly force: boolean;
}

export interface LoginFlagsRaw {
  readonly deviceAuth: boolean | undefined;
  readonly noInput: boolean | undefined;
  readonly force: boolean | undefined;
}

type MainLayerCarry =
  | Analytics
  | Browser
  | CliConfig
  | Credentials
  | HttpClient
  | Input
  | Output
  | Stdin
  | TelemetryRuntime
  | Workspaces;

const LOGIN_COMPLETE = "login complete" as const;

export const loginEffect = (
  flags: LoginFlags,
): Effect.Effect<void, CliError, MainLayerCarry> =>
  loginCore(flags).pipe(Effect.mapError(remapTransportErrors));

export const loginEffectFromFlags = (
  raw: LoginFlagsRaw,
): ReturnType<typeof loginEffect> =>
  loginEffect({
    deviceAuth: raw.deviceAuth ?? false,
    noInput: raw.noInput ?? false,
    force: raw.force ?? false,
  });

const renderSuccess = Effect.fnUntraced(function* (identity: CallerIdentity) {
  const config = yield* CliConfig;
  const output = yield* Output;
  const who = identity.displayName ?? identity.email;
  yield* output.success(
    who.length > 0 ? `signed in as ${who} — ${identity.tenantName}` : LOGIN_COMPLETE,
    {
      status: "complete",
      token_saved: true,
      api_url: config.apiUrl,
      email: identity.email,
      tenant_name: identity.tenantName,
    },
  );
});

const persistSuccess = Effect.fnUntraced(function* (
  oauthConfig: CliOAuthConfig,
  tokens: OAuthTokens,
) {
  const config = yield* CliConfig;
  const credentials = yield* Credentials;
  const redacted = Redacted.make(tokens.idToken);
  yield* runWithRefreshLock(
    credentials,
    credentials.saveAccessToken({
      token: redacted,
      refreshToken: tokens.refreshToken !== null ? Redacted.make(tokens.refreshToken) : null,
      expiresAt: tokens.expiresAt,
      issuer: oauthConfig.issuer,
      clientId: oauthConfig.client_id,
      tokenEndpoint: oauthConfig.endpoints?.tokenEndpoint ?? null,
      revocationEndpoint: oauthConfig.endpoints?.revocationEndpoint ?? null,
      apiUrl: config.apiUrl,
    }),
  );
  return redacted;
});

const completeLogin = Effect.fnUntraced(function* (
  oauthConfig: CliOAuthConfig,
  tokens: OAuthTokens,
) {
  const redacted = yield* persistSuccess(oauthConfig, tokens);
  const identity = yield* readIdentity(redacted).pipe(
    Effect.catch(rollbackOnIdentityFailure),
  );
  yield* hydrateWorkspacesAfterLogin(redacted);
  yield* captureLoginCompleted(tokens.idToken);
  return identity;
});

const deviceGrantLogin = Effect.fnUntraced(function* (oauthConfig: CliOAuthConfig) {
  const config = yield* CliConfig;
  const output = yield* Output;
  const fetchFn = config.fetchImpl ?? fetch;
  const tokens = yield* withSigintAbort((signal) =>
    Effect.gen(function* () {
      const auth = yield* startDeviceAuthorization(fetchFn, oauthConfig, signal);
      const verifyUrl = deviceVerificationUrl(oauthConfig, auth.user_code, auth);
      if (output.format === OUTPUT_FORMAT.text) {
        yield* output.printSection("Sign in to the agentsfleet CLI");
        yield* output.printKeyValue({
          verification_url: verifyUrl,
          user_code: auth.user_code,
        });
        yield* output.info("Open the link on your device. Allow only if the codes match.");
      } else {
        yield* output.warn(`Open ${verifyUrl} and approve code ${auth.user_code}`);
      }
      return yield* pollDeviceToken(fetchFn, oauthConfig, auth, signal);
    }),
  );
  return yield* completeLogin(oauthConfig, tokens);
});

const loginCore = Effect.fnUntraced(function* (flags: LoginFlags) {
  const config = yield* CliConfig;
  const stdin = yield* Stdin;

  const noInput = flags.noInput || !stdin.isTTY;
  yield* idempotencyCheck({ force: flags.force, noInput });

  if (!stdin.isTTY && !flags.deviceAuth) {
    return yield* Effect.fail(
      new InterruptedError({
        detail: "`agentsfleet login` needs an interactive terminal and browser authorization",
        suggestion: `set ${API_KEY_ENV} to an API key for unattended use, or pass --device-auth`,
      }),
    );
  }

  const baseConfig = yield* fetchCliOAuthConfig();
  const endpoints = yield* Effect.promise(() =>
    discoverOidcEndpoints(config.fetchImpl ?? fetch, baseConfig.issuer),
  );
  const oauthConfig: CliOAuthConfig = { ...baseConfig, endpoints };
  const identity = yield* flags.deviceAuth
    ? deviceGrantLogin(oauthConfig)
    : browserLogin(oauthConfig, (tokens) => completeLogin(oauthConfig, tokens));
  yield* renderSuccess(identity);
});

const remapTransportErrors = (err: CliError): CliError => {
  if (err._tag === CLI_ERROR_TAG.server) {
    return new AuthError({
      detail: err.detail,
      suggestion: "retry `agentsfleet login`",
      code: err.code,
      requestId: err.requestId,
    });
  }
  if (err._tag === CLI_ERROR_TAG.network) {
    return new AuthError({
      detail: err.detail,
      suggestion: "check network, then retry `agentsfleet login`",
      code: "NETWORK_UNREACHABLE",
    });
  }
  return err;
};
