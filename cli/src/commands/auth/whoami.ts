// `whoami` — who this terminal is signed in as.
//
// Answers two questions: where the credential came from (`source`), and whose
// it is. Always resolves live from `/v1/users/me` so tenant renames and scope
// changes at the identity provider are never masked by stale local metadata.

import { Effect, Option } from "effect";
import { CliConfig } from "../../services/config.ts";
import { Credentials } from "../../services/credentials.ts";
import { HttpClient } from "../../services/http-client.ts";
import { OUTPUT_FORMAT, Output } from "../../services/output.ts";
import { readIdentity, type CallerIdentity } from "../../lib/me-ping.ts";
import { AuthError, type CliError } from "../../errors/index.ts";
import { EMPTY_CELL } from "../../output/index.ts";
import { refreshStoredTokenIfNeeded } from "./token-refresh.ts";

// The wire words `credential_class` spells in
// rustd/crates/daemon/afd_api_wire/src/identity.rs, and what each one means to somebody
// reading a terminal. An unrecognised class renders as itself rather than as
// "unknown": a server that grew another class is still telling the truth.
const CREDENTIAL_PROSE: Readonly<Record<string, string>> = {
  session_token: "signed-in session",
  tenant_api_key: "tenant API key (AGENTSFLEET_API_KEY)",
};

const NOT_AUTHENTICATED =
  "not authenticated — run `agentsfleet login` to see who you are" as const;

const SOURCE_ENVIRONMENT = "environment" as const;
const SOURCE_FILE = "file" as const;

const SCOPE_SEPARATOR = ", " as const;
const NO_SCOPES = "none" as const;

const credentialProse = (wire: string): string =>
  CREDENTIAL_PROSE[wire] ?? wire;

const renderHuman = (
  identity: CallerIdentity,
  apiUrl: string,
  source: string,
): Effect.Effect<void, never, Output> =>
  Effect.gen(function* () {
    const output = yield* Output;
    yield* output.printSection("Identity");
    yield* output.printKeyValue({
      email: identity.email,
      name: identity.displayName ?? EMPTY_CELL,
      user_id: identity.userId,
      tenant: `${identity.tenantName} (${identity.tenantId})`,
      credential: credentialProse(identity.credential),
      source,
      api_url: apiUrl,
      scopes:
        identity.scopes.length > 0
          ? [...identity.scopes].join(SCOPE_SEPARATOR)
          : NO_SCOPES,
    });
  });

export const whoamiEffect: Effect.Effect<
  void,
  CliError,
  CliConfig | Credentials | HttpClient | Output
> = Effect.gen(function* () {
  const config = yield* CliConfig;
  const credentials = yield* Credentials;
  const output = yield* Output;

  const fromEnv = Option.isSome(config.accessToken);
  const stored = fromEnv ? null : yield* credentials.snapshot;
  const rawToken = fromEnv
    ? config.accessToken
    : (stored?.accessToken ?? Option.none());

  if (Option.isNone(rawToken)) {
    if (output.format !== OUTPUT_FORMAT.text) {
      yield* output.printJson({
        authenticated: false,
        source: null,
        api_url: config.apiUrl,
      });
    } else {
      yield* output.error(NOT_AUTHENTICATED);
    }
    return yield* Effect.fail(
      new AuthError({
        detail: "not authenticated",
        suggestion: "run `agentsfleet login`",
        code: "AUTH_REQUIRED",
      }),
    );
  }

  const token = stored !== null
    ? yield* refreshStoredTokenIfNeeded(stored, rawToken.value)
    : rawToken.value;
  const identity = yield* readIdentity(token);
  const source = fromEnv ? SOURCE_ENVIRONMENT : SOURCE_FILE;

  if (output.format !== OUTPUT_FORMAT.text) {
    yield* output.printJson({
      authenticated: true,
      user_id: identity.userId,
      email: identity.email,
      display_name: identity.displayName,
      tenant_id: identity.tenantId,
      tenant_name: identity.tenantName,
      credential: identity.credential,
      source,
      scopes: identity.scopes,
      api_url: config.apiUrl,
    });
  } else {
    yield* renderHuman(identity, config.apiUrl, source);
  }
});
