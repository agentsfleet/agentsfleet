// Standard OAuth 2.0 PKCE browser login (default) and RFC 8628 Device
// Authorization Grant (`--no-open`), exchanging the resulting OIDC `id_token`
// at `POST /v1/cli-credentials` for a durable `afc_` credential.

import { Effect, Redacted } from "effect";
import { Analytics } from "../../services/telemetry/analytics.service.ts";
import { TelemetryRuntime } from "../../services/telemetry/runtime.service.ts";
import { Browser } from "../../services/browser.service.ts";
import { CliConfig } from "../../services/config.ts";
import { API_KEY_ENV } from "../../constants/env.ts";
import { Credentials } from "../../services/credentials.ts";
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
} from "./login-oauth.ts";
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
import {
  exchangeForCredential,
  type MintedCredential,
} from "./login-exchange.ts";
import { rollbackOnIdentityFailure } from "./login-identity-rollback.ts";
import { browserLogin } from "./login-browser-flow.ts";
import { readIdentity, type CallerIdentity } from "../../lib/me-ping.ts";

export interface LoginFlags {
  readonly noOpen: boolean;
  readonly noInput: boolean;
  readonly force: boolean;
  readonly tokenName: string | undefined;
}

export interface LoginFlagsRaw {
  readonly noOpen: boolean | undefined;
  readonly noInput: boolean | undefined;
  readonly force: boolean | undefined;
  readonly tokenName: string | undefined;
}

const LOGIN_COMPLETE = "login complete" as const;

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

const persistSuccess = Effect.fnUntraced(function* (minted: MintedCredential) {
  const config = yield* CliConfig;
  const credentials = yield* Credentials;
  yield* credentials.saveAccessToken({
    token: minted.credential,
    sessionId: null,
    apiUrl: config.apiUrl,
    credentialId: minted.id,
    machineName: minted.machineName,
  });
  return minted.credential;
});

const completeLogin = Effect.fnUntraced(function* (idToken: string, tokenName?: string) {
  const minted = yield* exchangeForCredential(Redacted.make(idToken), tokenName);
  const redacted = yield* persistSuccess(minted);
  const identity = yield* readIdentity(redacted).pipe(
    Effect.catch(rollbackOnIdentityFailure),
  );
  yield* hydrateWorkspacesAfterLogin(redacted);
  yield* captureLoginCompleted(idToken);
  return identity;
});

const deviceGrantLogin = Effect.fnUntraced(function* (
  oauthConfig: CliOAuthConfig,
  tokenName?: string,
) {
  const config = yield* CliConfig;
  const output = yield* Output;
  const fetchFn = config.fetchImpl ?? fetch;
  return yield* withSigintAbort((signal) =>
    Effect.gen(function* () {
      const auth = yield* startDeviceAuthorization(fetchFn, oauthConfig, signal);
      const verifyUrl = deviceVerificationUrl(oauthConfig, auth.user_code);
      if (output.format === OUTPUT_FORMAT.text) {
        yield* output.printSection("Sign in to the agentsfleet CLI");
        yield* output.printKeyValue({
          verification_url: verifyUrl,
          user_code: auth.user_code,
        });
        yield* output.info("Open the link above in any browser and approve the code.");
      } else {
        yield* output.warn(`Open ${verifyUrl} and approve code ${auth.user_code}`);
      }
      const idToken = yield* pollDeviceToken(fetchFn, oauthConfig, auth, signal);
      return yield* completeLogin(idToken, tokenName);
    }),
  );
});

const loginCore = Effect.fnUntraced(function* (flags: LoginFlags) {
  const config = yield* CliConfig;
  const stdin = yield* Stdin;

  const noInput = flags.noInput || !stdin.isTTY;
  yield* idempotencyCheck({ force: flags.force, noInput });

  if (!stdin.isTTY) {
    return yield* Effect.fail(
      new InterruptedError({
        detail: "`agentsfleet login` needs an interactive terminal and browser authorization",
        suggestion: `set ${API_KEY_ENV} to a tenant API key for unattended use`,
      }),
    );
  }

  const oauthConfig = yield* fetchCliOAuthConfig();
  const identity = yield* flags.noOpen || config.noOpen
    ? deviceGrantLogin(oauthConfig, flags.tokenName)
    : browserLogin(oauthConfig, (idToken) => completeLogin(idToken, flags.tokenName));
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

export const loginEffect = (
  flags: LoginFlags,
): Effect.Effect<void, CliError, MainLayerCarry> =>
  loginCore(flags).pipe(Effect.mapError(remapTransportErrors));

export const loginEffectFromFlags = (
  raw: LoginFlagsRaw,
): ReturnType<typeof loginEffect> =>
  loginEffect({
    noOpen: raw.noOpen ?? false,
    noInput: raw.noInput ?? false,
    force: raw.force ?? false,
    tokenName: raw.tokenName,
  });
