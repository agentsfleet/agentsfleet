// OAuth 2.0 refresh-token rotation and token revocation helpers for
// `agentsfleet` CLI session lifecycle (`token-refresh.ts` and `logout.ts`).

import type { AuthError } from "../../errors/index.ts";
import type { FetchImpl } from "../../lib/http.ts";
import type { OAuthTokens } from "./login-oauth.ts";

import { Effect } from "effect";
import {
  extractOAuthTokens,
  oauthAuthError,
  oauthErrorDetail,
  postOAuthForm,
  trimSlash,
} from "./login-oauth.ts";
import { isSafeEndpointUrl, isSafeSameOrigin } from "./login-oauth-endpoint.ts";

// not a limit: brief pause before one retry on a transient token refresh blip
const REFRESH_RETRY_DELAY_MS = 250;

export const refreshIdToken = (
  fetchFn: FetchImpl,
  params: {
    readonly issuer: string;
    readonly clientId: string;
    readonly refreshToken: string;
    readonly tokenEndpoint?: string | null;
  },
): Effect.Effect<OAuthTokens, AuthError> => {
  if (!isSafeEndpointUrl(params.issuer)) {
    return Effect.fail(oauthAuthError("stored OAuth issuer URL is unsafe"));
  }
  if (params.tokenEndpoint && !isSafeSameOrigin(params.tokenEndpoint, params.issuer)) {
    return Effect.fail(oauthAuthError("stored OAuth token endpoint URL is unsafe"));
  }
  const tokenUrl = params.tokenEndpoint
    ? trimSlash(params.tokenEndpoint)
    : `${trimSlash(params.issuer)}/oauth/token`;
  const form = {
    grant_type: "refresh_token",
    client_id: params.clientId,
    refresh_token: params.refreshToken,
  };
  const attemptOnce = (): Effect.Effect<
    OAuthTokens,
    { readonly error: AuthError; readonly retryable: boolean }
  > =>
    Effect.tryPromise({
      try: () => postOAuthForm(fetchFn, tokenUrl, form),
      catch: (err) => ({
        error: oauthAuthError(
          `OAuth session refresh failed: ${err instanceof Error ? err.message : String(err)}`,
        ),
        retryable: true,
      }),
    }).pipe(
      Effect.flatMap(({ status, body }) => {
        const tokens = extractOAuthTokens(status, body);
        if (tokens !== null) return Effect.succeed(tokens);
        return Effect.fail({
          error: oauthAuthError(
            oauthErrorDetail(body, `OAuth session refresh failed (HTTP ${status})`),
          ),
          retryable: isTransientRefreshStatus(status),
        });
      }),
    );
  return attemptOnce().pipe(
    Effect.catch((first) =>
      first.retryable
        ? Effect.sleep(REFRESH_RETRY_DELAY_MS).pipe(
            Effect.andThen(attemptOnce()),
            Effect.mapError((second) => second.error),
          )
        : Effect.fail(first.error),
    ),
  );
};

export const revokeRefreshToken = (
  fetchFn: FetchImpl,
  params: {
    readonly issuer: string;
    readonly clientId: string;
    readonly refreshToken: string;
    readonly revocationEndpoint?: string | null;
  },
): Effect.Effect<string | null> => {
  if (!isSafeEndpointUrl(params.issuer)) {
    return Effect.succeed("stored OAuth issuer URL is unsafe");
  }
  if (params.revocationEndpoint && !isSafeSameOrigin(params.revocationEndpoint, params.issuer)) {
    return Effect.succeed("stored OAuth revocation endpoint URL is unsafe");
  }
  const revokeUrl = params.revocationEndpoint
    ? trimSlash(params.revocationEndpoint)
    : `${trimSlash(params.issuer)}/oauth/token/revoke`;
  return Effect.tryPromise({
    try: () =>
      postOAuthForm(fetchFn, revokeUrl, {
        client_id: params.clientId,
        token: params.refreshToken,
        token_type_hint: "refresh_token",
      }),
    catch: (err) => (err instanceof Error ? err.message : String(err)),
  }).pipe(
    Effect.match({
      onSuccess: ({ status, body }) =>
        status >= 200 && status < 300
          ? null
          : oauthErrorDetail(body, `OAuth token revoke failed (HTTP ${status})`),
      onFailure: (message) => message,
    }),
  );
};

const isTransientRefreshStatus = (status: number): boolean =>
  status === 429 || status >= 500;
