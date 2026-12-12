// Transparent OIDC `id_token` refresh using Clerk's rotating `refresh_token`.
// Shared by `resolveAuthToken`, `whoami`, and scoped help discovery so an
// expiring CLI session silently rotates once instead of bouncing with 401.

import { Effect, Option, Redacted } from "effect";
import { TOKEN_REFRESH_SKEW_MS } from "../../constants/cli-credential.ts";
import type { AuthError, UnexpectedError } from "../../errors/index.ts";
import { CliConfig } from "../../services/config.ts";
import { Credentials, type CredentialsSnapshot } from "../../services/credentials.ts";
import { refreshIdToken } from "./login-oauth.ts";

export const needsTokenRefresh = (stored: CredentialsSnapshot, nowMs: number = Date.now()): boolean =>
  stored.expiresAt !== null &&
  nowMs >= stored.expiresAt - TOKEN_REFRESH_SKEW_MS &&
  Option.isSome(stored.refreshToken) &&
  stored.issuer !== null &&
  stored.clientId !== null;

export const refreshStoredTokenIfNeeded = (
  stored: CredentialsSnapshot,
  current: Redacted.Redacted<string>,
): Effect.Effect<Redacted.Redacted<string>, AuthError | UnexpectedError, CliConfig | Credentials> =>
  Effect.gen(function* () {
    if (!needsTokenRefresh(stored)) return current;
    const config = yield* CliConfig;
    const credentials = yield* Credentials;
    const refreshToken = Option.getOrThrow(stored.refreshToken);
    const refreshed = yield* refreshIdToken(config.fetchImpl ?? fetch, {
      issuer: stored.issuer as string,
      clientId: stored.clientId as string,
      refreshToken: Redacted.value(refreshToken),
    });
    const nextToken = Redacted.make(refreshed.idToken);
    yield* credentials.saveAccessToken({
      token: nextToken,
      refreshToken:
        refreshed.refreshToken !== null ? Redacted.make(refreshed.refreshToken) : refreshToken,
      expiresAt: refreshed.expiresAt,
      issuer: stored.issuer,
      clientId: stored.clientId,
      apiUrl: stored.apiUrl ?? undefined,
    });
    return nextToken;
  });
