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

const performRefresh = (
  stored: CredentialsSnapshot,
  current: Redacted.Redacted<string>,
): Effect.Effect<Redacted.Redacted<string>, AuthError | UnexpectedError, CliConfig | Credentials> =>
  Effect.gen(function* () {
    const config = yield* CliConfig;
    const credentials = yield* Credentials;
    // Re-read credentials inside the exclusive lock so if a sibling CLI process
    // already rotated the single-use refresh_token while we waited, we reuse its
    // fresh id_token instead of replaying the spent refresh_token.
    const latest = yield* credentials.snapshot;
    const active = Option.isSome(latest.accessToken) ? latest : stored;
    const activeToken = Option.isSome(latest.accessToken) ? latest.accessToken.value : current;
    if (!needsTokenRefresh(active)) return activeToken;
    const refreshToken = Option.getOrThrow(active.refreshToken);
    const refreshed = yield* refreshIdToken(config.fetchImpl ?? fetch, {
      issuer: active.issuer as string,
      clientId: active.clientId as string,
      refreshToken: Redacted.value(refreshToken),
    });
    const nextToken = Redacted.make(refreshed.idToken);
    yield* credentials.saveAccessToken({
      token: nextToken,
      refreshToken:
        refreshed.refreshToken !== null ? Redacted.make(refreshed.refreshToken) : refreshToken,
      expiresAt: refreshed.expiresAt,
      issuer: active.issuer,
      clientId: active.clientId,
      apiUrl: active.apiUrl ?? undefined,
    });
    return nextToken;
  });

export const refreshStoredTokenIfNeeded = (
  stored: CredentialsSnapshot,
  current: Redacted.Redacted<string>,
): Effect.Effect<Redacted.Redacted<string>, AuthError | UnexpectedError, CliConfig | Credentials> =>
  Effect.gen(function* () {
    if (!needsTokenRefresh(stored)) return current;
    const credentials = yield* Credentials;
    const run = performRefresh(stored, current);
    return yield* (credentials.withRefreshLock ? credentials.withRefreshLock(run) : run);
  });
