// Transparent OIDC `id_token` refresh using Clerk's rotating `refresh_token`.
// Shared by `resolveAuthToken` and `whoami` so an expiring CLI session
// silently rotates once under an exclusive lock instead of bouncing with 401.

import { Effect, Option, Redacted } from "effect";
import { TOKEN_REFRESH_SKEW_MS } from "../../constants/cli-credential.ts";
import type { AuthError, UnexpectedError } from "../../errors/index.ts";
import { CliConfig } from "../../services/config.ts";
import { Credentials, type CredentialsSnapshot } from "../../services/credentials.ts";
import { oauthAuthError, refreshIdToken } from "./login-oauth.ts";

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
    const credentials = yield* Credentials;
    const run = performRefresh();
    return yield* (credentials.withRefreshLock ? credentials.withRefreshLock(run) : run);
  });

const performRefresh = (): Effect.Effect<
  Redacted.Redacted<string>,
  AuthError | UnexpectedError,
  CliConfig | Credentials
> =>
  Effect.gen(function* () {
    const config = yield* CliConfig;
    const credentials = yield* Credentials;
    // Re-read credentials inside the exclusive lock: if a sibling CLI process
    // already rotated the single-use refresh_token while we waited, reuse its
    // fresh id_token; if a concurrent logout cleared the file, fail closed.
    const latest = yield* credentials.snapshot;
    if (Option.isNone(latest.accessToken)) {
      return yield* Effect.fail(
        oauthAuthError("session was cleared while refreshing credentials"),
      );
    }
    if (!needsTokenRefresh(latest)) return latest.accessToken.value;
    const refreshToken = Option.getOrThrow(latest.refreshToken);
    const refreshed = yield* refreshIdToken(config.fetchImpl ?? fetch, {
      issuer: latest.issuer as string,
      clientId: latest.clientId as string,
      refreshToken: Redacted.value(refreshToken),
    });
    const nextToken = Redacted.make(refreshed.idToken);
    yield* credentials.saveAccessToken({
      token: nextToken,
      refreshToken:
        refreshed.refreshToken !== null ? Redacted.make(refreshed.refreshToken) : refreshToken,
      expiresAt: refreshed.expiresAt,
      issuer: latest.issuer,
      clientId: latest.clientId,
      apiUrl: latest.apiUrl ?? undefined,
    });
    return nextToken;
  });
