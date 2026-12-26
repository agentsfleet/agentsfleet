// Standard OAuth 2.0 PKCE (RFC 7636) discovery, authorization-code exchange,
// refresh-token rotation, and token revocation helpers for `agentsfleet login`
// and `agentsfleet logout`.
//
// Zero custom cryptography: uses Node/Web standard SHA-256 + base64url PKCE
// (`S256`) and Clerk's standard `/oauth/{authorize,token}` + `/oauth/token/revoke` endpoints.

import type { FetchImpl } from "../../lib/http.ts";
import type { NetworkError, ServerError } from "../../errors/index.ts";
import type { OidcEndpoints } from "./login-oauth-discovery.ts";

import { createHash, randomBytes } from "node:crypto";
import { Effect } from "effect";
import { HTTP_METHOD } from "../../constants/http-method.ts";
import { AuthError, InterruptedError } from "../../errors/index.ts";
import { AUTH_CLI_CONFIG_PATH } from "../../lib/api-paths.ts";
import { isRecord, isString } from "../../lib/guards.ts";
import { decodeTokenPayload } from "../../program/auth-token.ts";
import { HttpClient } from "../../services/http-client.ts";

export interface CliOAuthConfig {
  readonly issuer: string;
  readonly client_id: string;
  readonly app_url: string;
  readonly endpoints?: OidcEndpoints;
}

export interface PkcePair {
  readonly verifier: string;
  readonly challenge: string;
  readonly state: string;
}

export interface OAuthTokens {
  readonly idToken: string;
  readonly refreshToken: string | null;
  readonly expiresAt: number | null;
}

export const OAUTH_SCOPE = "openid profile email offline_access" as const;
export const RETRY_LOGIN = "retry `agentsfleet login`";
const FORM_CONTENT_TYPE = "application/x-www-form-urlencoded";
// limit: CL03
export const OAUTH_REQUEST_TIMEOUT_MS = 15_000;
/** The body bound the server reads its own identity replies under. */
// limit: CL03
export const MAX_OAUTH_RESPONSE_BYTES = 1024 * 1024;
const ERR_OAUTH_EXCHANGE = "UZ-AUTH-025" as const;

export const oauthAuthError = (
  detail: string,
  code: string = ERR_OAUTH_EXCHANGE,
): InstanceType<typeof AuthError> =>
  new AuthError({ detail, suggestion: RETRY_LOGIN, code });

export const pkceChallenge = (verifier: string): string =>
  createHash("sha256").update(verifier, "ascii").digest("base64url");

export const generatePkcePair = (): PkcePair => {
  const verifier = base64Url(randomBytes(32));
  return {
    verifier,
    challenge: pkceChallenge(verifier),
    state: base64Url(randomBytes(32)),
  };
};

export const trimSlash = (url: string): string => url.replace(/\/+$/, "");

export const decodeCliOAuthConfig = (raw: unknown): CliOAuthConfig | null => {
  if (!isRecord(raw)) return null;
  if (!isString(raw["issuer"]) || !isString(raw["client_id"]) || !isString(raw["app_url"])) {
    return null;
  }
  const issuer = trimSlash(raw["issuer"].trim());
  const clientId = raw["client_id"].trim();
  const appUrl = trimSlash(raw["app_url"].trim());
  if (!clientId || !isSafeEndpointUrl(issuer) || !isSafeEndpointUrl(appUrl)) return null;
  return { issuer, client_id: clientId, app_url: appUrl };
};

export const fetchCliOAuthConfig = (): Effect.Effect<
  CliOAuthConfig,
  AuthError | NetworkError | ServerError,
  HttpClient
> =>
  Effect.gen(function* () {
    const http = yield* HttpClient;
    const raw = yield* http.request<unknown>({
      path: AUTH_CLI_CONFIG_PATH,
      method: HTTP_METHOD.get,
    });
    const parsed = decodeCliOAuthConfig(raw);
    if (parsed === null) {
      return yield* Effect.fail(
        oauthAuthError("server returned an invalid CLI OAuth configuration"),
      );
    }
    return parsed;
  });

export const buildAuthorizeUrl = (
  cfg: CliOAuthConfig,
  redirectUri: string,
  pkce: PkcePair,
): string => {
  const params = new URLSearchParams({
    client_id: cfg.client_id,
    redirect_uri: redirectUri,
    response_type: "code",
    scope: OAUTH_SCOPE,
    code_challenge: pkce.challenge,
    code_challenge_method: "S256",
    state: pkce.state,
  });
  const authorizeBase =
    cfg.endpoints?.authorizationEndpoint ?? `${trimSlash(cfg.issuer)}/oauth/authorize`;
  return `${authorizeBase}?${params.toString()}`;
};

export const postOAuthForm = async (
  fetchFn: FetchImpl,
  url: string,
  params: Record<string, string>,
  signal?: AbortSignal,
): Promise<{ readonly status: number; readonly body: Record<string, unknown> }> => {
  const timeout = AbortSignal.timeout(OAUTH_REQUEST_TIMEOUT_MS);
  const requestSignal = signal ? AbortSignal.any([signal, timeout]) : timeout;
  const response = await fetchFn(url, {
    method: HTTP_METHOD.post,
    headers: {
      "Content-Type": FORM_CONTENT_TYPE,
      Accept: "application/json",
    },
    body: new URLSearchParams(params).toString(),
    redirect: "error",
    signal: requestSignal,
  });
  const text = await readBoundedText(response, MAX_OAUTH_RESPONSE_BYTES);
  try {
    const parsed: unknown = JSON.parse(text);
    return {
      status: response.status,
      body: isRecord(parsed) ? parsed : {},
    };
  } catch {
    return { status: response.status, body: {} };
  }
};

export const oauthErrorDetail = (body: Record<string, unknown>, fallback: string): string => {
  const desc = body["error_description"];
  if (isString(desc) && desc.trim().length > 0) return desc.trim();
  const code = body["error"];
  if (isString(code) && code.trim().length > 0) return code.trim();
  return fallback;
};

export const extractOAuthTokens = (
  status: number,
  body: Record<string, unknown>,
): OAuthTokens | null => {
  const idToken = body["id_token"];
  if (status < 200 || status >= 300 || !isString(idToken) || idToken.length === 0) {
    return null;
  }
  const rawRefresh = body["refresh_token"];
  const refreshToken = isString(rawRefresh) && rawRefresh.length > 0 ? rawRefresh : null;
  const jwtExp = decodeTokenPayload(idToken)?.exp;
  const expiresIn = body["expires_in"];
  const expiresAt =
    typeof jwtExp === "number" && Number.isFinite(jwtExp) && jwtExp > 0
      ? jwtExp * 1000
      : typeof expiresIn === "number" && Number.isFinite(expiresIn) && expiresIn > 0
        ? Date.now() + expiresIn * 1000
        : null;
  return { idToken, refreshToken, expiresAt };
};

export const exchangeAuthCode = (
  fetchFn: FetchImpl,
  cfg: CliOAuthConfig,
  params: {
    readonly code: string;
    readonly verifier: string;
    readonly redirectUri: string;
    readonly signal?: AbortSignal;
  },
): Effect.Effect<OAuthTokens, AuthError | InterruptedError> => {
  const tokenEndpoint =
    cfg.endpoints?.tokenEndpoint ?? `${trimSlash(cfg.issuer)}/oauth/token`;
  return Effect.tryPromise({
    try: () =>
      postOAuthForm(
        fetchFn,
        tokenEndpoint,
        {
          grant_type: "authorization_code",
          client_id: cfg.client_id,
          code: params.code,
          code_verifier: params.verifier,
          redirect_uri: params.redirectUri,
        },
        params.signal,
      ),
    catch: (err) => {
      if (params.signal?.aborted) {
        return new InterruptedError({ detail: "login canceled", suggestion: RETRY_LOGIN });
      }
      return oauthAuthError(
        `OAuth token exchange failed: ${err instanceof Error ? err.message : String(err)}`,
      );
    },
  }).pipe(
    Effect.flatMap(({ status, body }) => {
      const tokens = extractOAuthTokens(status, body);
      if (tokens !== null) return Effect.succeed(tokens);
      return Effect.fail(
        oauthAuthError(oauthErrorDetail(body, `OAuth token exchange failed (HTTP ${status})`)),
      );
    }),
  );
};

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
  return Effect.tryPromise({
    try: () =>
      postOAuthForm(fetchFn, tokenUrl, {
        grant_type: "refresh_token",
        client_id: params.clientId,
        refresh_token: params.refreshToken,
      }),
    catch: (err) =>
      oauthAuthError(
        `OAuth session refresh failed: ${err instanceof Error ? err.message : String(err)}`,
      ),
  }).pipe(
    Effect.flatMap(({ status, body }) => {
      const tokens = extractOAuthTokens(status, body);
      if (tokens !== null) return Effect.succeed(tokens);
      return Effect.fail(
        oauthAuthError(oauthErrorDetail(body, `OAuth session refresh failed (HTTP ${status})`)),
      );
    }),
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

export const isSafeEndpointUrl = (raw: string): boolean => {
  try {
    const parsed = new URL(raw);
    if (parsed.username || parsed.password || parsed.search || parsed.hash) return false;
    if (parsed.protocol === "https:") return true;
    return parsed.protocol === "http:" && isLoopbackHost(parsed.hostname);
  } catch {
    return false;
  }
};

const isSafeSameOrigin = (candidate: string, issuer: string): boolean =>
  isSafeEndpointUrl(candidate) && new URL(candidate).origin === new URL(issuer).origin;

const base64Url = (bytes: Uint8Array): string =>
  Buffer.from(bytes).toString("base64url");

const isLoopbackHost = (hostname: string): boolean =>
  hostname === "localhost" || hostname === "127.0.0.1" || hostname === "[::1]";

export const readBoundedText = async (response: Response, maxBytes: number): Promise<string> => {
  const declared = Number(response.headers?.get("content-length"));
  if (Number.isFinite(declared) && declared > maxBytes) {
    await response.body?.cancel();
    throw new Error(`OAuth response exceeded ${maxBytes} bytes`);
  }
  if (!response.body) {
    const text = await response.text();
    if (Buffer.byteLength(text, "utf8") > maxBytes) {
      throw new Error(`OAuth response exceeded ${maxBytes} bytes`);
    }
    return text;
  }
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      total += value.byteLength;
      if (total > maxBytes) {
        await reader.cancel();
        throw new Error(`OAuth response exceeded ${maxBytes} bytes`);
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }
  return new TextDecoder().decode(Buffer.concat(chunks, total));
};
