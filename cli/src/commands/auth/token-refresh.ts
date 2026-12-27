// Transparent OIDC `id_token` refresh using Clerk's rotating `refresh_token`.
// Shared by `resolveAuthToken` and `whoami` so an expiring CLI session
// silently rotates once under an exclusive lock instead of bouncing with 401.

import type { AuthError, UnexpectedError } from "../../errors/index.ts";
import { Effect, Option, Redacted } from "effect";
import { TOKEN_REFRESH_SKEW_MS } from "../../constants/cli-credential.ts";
import { extractDistinctIdFromToken } from "../../program/auth-token.ts";
import { CliConfig } from "../../services/config.ts";
import {
  Credentials,
  runWithRefreshLock,
  type CredentialsSnapshot,
} from "../../services/credentials.ts";
import { oauthAuthError } from "./login-oauth.ts";
import { refreshIdToken } from "./login-oauth-refresh.ts";

const DETAIL_SESSION_CLEARED = "session was cleared while refreshing credentials";
const DETAIL_CREDENTIALS_CHANGED =
  "saved credentials changed while refreshing — retry the command";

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
    return yield* runWithRefreshLock(credentials, performRefresh(stored, current));
  });

const isSameSession = (
  original: CredentialsSnapshot,
  current: Redacted.Redacted<string>,
  latest: CredentialsSnapshot,
  latestToken: Redacted.Redacted<string>,
): boolean => {
  const originalSub = extractDistinctIdFromToken(Redacted.value(current));
  const latestSub = extractDistinctIdFromToken(Redacted.value(latestToken));
  return (
    latest.apiUrl === original.apiUrl &&
    latest.issuer === original.issuer &&
    latest.clientId === original.clientId &&
    originalSub !== null &&
    latestSub === originalSub
  );
};

const performRefresh = (
  original: CredentialsSnapshot,
  current: Redacted.Redacted<string>,
): Effect.Effect<
  Redacted.Redacted<string>,
  AuthError | UnexpectedError,
  CliConfig | Credentials
> =>
  Effect.gen(function* () {
    const config = yield* CliConfig;
    const credentials = yield* Credentials;
    // Re-read credentials inside the exclusive lock: if a sibling CLI process
    // already rotated the single-use refresh_token for this exact deployment
    // and user, reuse its fresh id_token; if a concurrent logout cleared the
    // file or switched deployments/accounts, fail closed.
    const latest = yield* credentials.snapshot;
    if (Option.isNone(latest.accessToken)) {
      return yield* Effect.fail(oauthAuthError(DETAIL_SESSION_CLEARED));
    }
    if (!isSameSession(original, current, latest, latest.accessToken.value)) {
      return yield* Effect.fail(oauthAuthError(DETAIL_CREDENTIALS_CHANGED));
    }
    if (!needsTokenRefresh(latest)) return latest.accessToken.value;
    const refreshToken = Option.getOrThrow(latest.refreshToken);
    const refreshed = yield* refreshIdToken(config.fetchImpl ?? fetch, {
      issuer: latest.issuer as string,
      clientId: latest.clientId as string,
      refreshToken: Redacted.value(refreshToken),
      tokenEndpoint: latest.tokenEndpoint ?? null,
    });
    const nextToken = Redacted.make(refreshed.idToken);
    yield* credentials.saveAccessToken({
      token: nextToken,
      refreshToken:
        refreshed.refreshToken !== null ? Redacted.make(refreshed.refreshToken) : refreshToken,
      expiresAt: refreshed.expiresAt,
      issuer: latest.issuer,
      clientId: latest.clientId,
      tokenEndpoint: latest.tokenEndpoint ?? null,
      revocationEndpoint: latest.revocationEndpoint ?? null,
      apiUrl: latest.apiUrl ?? undefined,
    });
    return nextToken;
  });
