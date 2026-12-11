// Standard OAuth 2.0 PKCE (RFC 7636) and Device Authorization Grant (RFC 8628)
// helpers for `agentsfleet login`.
//
// Zero custom cryptography: uses Node/Web standard SHA-256 + base64url PKCE
// (`S256`) and Clerk's standard `/oauth/{authorize,device_authorization,token}`
// endpoints, exchanging the resulting OIDC `id_token` at `POST /v1/cli-credentials`.

import { createHash, randomBytes } from "node:crypto";
import { Effect } from "effect";
import { AUTH_CLI_CONFIG_PATH } from "../../lib/api-paths.ts";
import { HTTP_METHOD } from "../../constants/http-method.ts";
import { HttpClient } from "../../services/http-client.ts";
import {
  AuthError,
  InterruptedError,
  SessionAbortedError,
  type CliError,
  type NetworkError,
  type ServerError,
} from "../../errors/index.ts";
import { isString } from "../../lib/guards.ts";
import type { FetchImpl } from "../../lib/http.ts";

export const OAUTH_SCOPE = "openid profile email" as const;
const FORM_CONTENT_TYPE = "application/x-www-form-urlencoded";
const OAUTH_REQUEST_TIMEOUT_MS = 15_000;
const DEVICE_GRANT_TYPE = "urn:ietf:params:oauth:grant-type:device_code";
const DEFAULT_POLL_INTERVAL_SECONDS = 5;
const SLOW_DOWN_INCREMENT_SECONDS = 5;
const RETRY_LOGIN = "retry `agentsfleet login`";
const ERR_OAUTH_EXCHANGE = "UZ-AUTH-025" as const;

const oauthAuthError = (detail: string, code: string = ERR_OAUTH_EXCHANGE): InstanceType<typeof AuthError> =>
  new AuthError({ detail, suggestion: RETRY_LOGIN, code });

export interface CliOAuthConfig {
  readonly issuer: string;
  readonly client_id: string;
  readonly app_url: string;
}

export interface PkcePair {
  readonly verifier: string;
  readonly challenge: string;
  readonly state: string;
}

export interface DeviceAuthorizationResponse {
  readonly device_code: string;
  readonly user_code: string;
  readonly verification_uri: string;
  readonly verification_uri_complete?: string;
  readonly expires_in: number;
  readonly interval: number;
}

const base64Url = (bytes: Uint8Array): string =>
  Buffer.from(bytes).toString("base64url");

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

const trimSlash = (url: string): string => url.replace(/\/+$/, "");

const isLoopbackHost = (hostname: string): boolean =>
  hostname === "localhost" || hostname === "127.0.0.1" || hostname === "[::1]";

const isSafeEndpointUrl = (raw: string): boolean => {
  try {
    const parsed = new URL(raw);
    if (parsed.username || parsed.password || parsed.search || parsed.hash) return false;
    if (parsed.protocol === "https:") return true;
    return parsed.protocol === "http:" && isLoopbackHost(parsed.hostname);
  } catch {
    return false;
  }
};

export const decodeCliOAuthConfig = (raw: unknown): CliOAuthConfig | null => {
  if (raw === null || typeof raw !== "object") return null;
  const obj = raw as Record<string, unknown>;
  if (!isString(obj["issuer"]) || !isString(obj["client_id"]) || !isString(obj["app_url"])) {
    return null;
  }
  const issuer = trimSlash(obj["issuer"].trim());
  const clientId = obj["client_id"].trim();
  const appUrl = trimSlash(obj["app_url"].trim());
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
  return `${trimSlash(cfg.issuer)}/oauth/authorize?${params.toString()}`;
};

export const deviceVerificationUrl = (
  cfg: CliOAuthConfig,
  userCode: string,
): string => {
  const params = new URLSearchParams({ user_code: userCode });
  return `${trimSlash(cfg.app_url)}/oauth/device?${params.toString()}`;
};

const postForm = async (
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
    signal: requestSignal,
  });
  const text = await response.text();
  try {
    const parsed: unknown = JSON.parse(text);
    return {
      status: response.status,
      body: parsed !== null && typeof parsed === "object" ? (parsed as Record<string, unknown>) : {},
    };
  } catch {
    return { status: response.status, body: {} };
  }
};

const oauthErrorDetail = (body: Record<string, unknown>, fallback: string): string => {
  const desc = body["error_description"];
  if (isString(desc) && desc.trim().length > 0) return desc.trim();
  const code = body["error"];
  if (isString(code) && code.trim().length > 0) return code.trim();
  return fallback;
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
): Effect.Effect<string, AuthError> =>
  Effect.tryPromise({
    try: () =>
      postForm(
        fetchFn,
        `${trimSlash(cfg.issuer)}/oauth/token`,
        {
          grant_type: "authorization_code",
          client_id: cfg.client_id,
          code: params.code,
          code_verifier: params.verifier,
          redirect_uri: params.redirectUri,
        },
        params.signal,
      ),
    catch: (err) =>
      oauthAuthError(
        `OAuth token exchange failed: ${err instanceof Error ? err.message : String(err)}`,
      ),
  }).pipe(
    Effect.flatMap(({ status, body }) => {
      const idToken = body["id_token"];
      if (status >= 200 && status < 300 && isString(idToken) && idToken.length > 0) {
        return Effect.succeed(idToken);
      }
      return Effect.fail(
        oauthAuthError(oauthErrorDetail(body, `OAuth token exchange failed (HTTP ${status})`)),
      );
    }),
  );

const decodeDeviceAuthorization = (
  body: Record<string, unknown>,
  cfg: CliOAuthConfig,
): DeviceAuthorizationResponse | null => {
  const deviceCode = body["device_code"];
  const userCode = body["user_code"];
  if (!isString(deviceCode) || !deviceCode || !isString(userCode) || !userCode) {
    return null;
  }
  const expiresRaw = body["expires_in"];
  const intervalRaw = body["interval"];
  const verificationUri = isString(body["verification_uri"]) && body["verification_uri"]
    ? body["verification_uri"]
    : `${trimSlash(cfg.app_url)}/oauth/device`;
  return {
    device_code: deviceCode,
    user_code: userCode,
    verification_uri: verificationUri,
    ...(isString(body["verification_uri_complete"])
      ? { verification_uri_complete: body["verification_uri_complete"] }
      : {}),
    expires_in: typeof expiresRaw === "number" && expiresRaw > 0 ? expiresRaw : 600,
    interval:
      typeof intervalRaw === "number" && intervalRaw > 0
        ? intervalRaw
        : DEFAULT_POLL_INTERVAL_SECONDS,
  };
};

export const startDeviceAuthorization = (
  fetchFn: FetchImpl,
  cfg: CliOAuthConfig,
  signal?: AbortSignal,
): Effect.Effect<DeviceAuthorizationResponse, AuthError> =>
  Effect.tryPromise({
    try: () =>
      postForm(
        fetchFn,
        `${trimSlash(cfg.issuer)}/oauth/device_authorization`,
        { client_id: cfg.client_id, scope: OAUTH_SCOPE },
        signal,
      ),
    catch: (err) =>
      oauthAuthError(
        `device authorization request failed: ${err instanceof Error ? err.message : String(err)}`,
      ),
  }).pipe(
    Effect.flatMap(({ status, body }) => {
      if (status >= 200 && status < 300) {
        const decoded = decodeDeviceAuthorization(body, cfg);
        if (decoded !== null) return Effect.succeed(decoded);
      }
      return Effect.fail(
        oauthAuthError(oauthErrorDetail(body, `device authorization failed (HTTP ${status})`)),
      );
    }),
  );

export type SleepFn = (ms: number, signal?: AbortSignal) => Promise<void>;

const defaultSleep: SleepFn = (ms, signal) =>
  new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      signal?.removeEventListener("abort", onAbort);
      resolve();
    }, ms);
    const onAbort = (): void => {
      clearTimeout(timer);
      reject(new Error("aborted"));
    };
    signal?.addEventListener("abort", onAbort, { once: true });
  });

const classifyDevicePollError = (
  status: number,
  body: Record<string, unknown>,
): "pending" | "slow_down" | CliError => {
  const errCode = isString(body["error"]) ? body["error"] : "";
  if (errCode === "authorization_pending") return "pending";
  if (errCode === "slow_down") return "slow_down";
  if (errCode === "access_denied") {
    return new SessionAbortedError({
      detail: "login was denied in your browser",
      suggestion: RETRY_LOGIN,
    });
  }
  if (errCode === "expired_token") {
    return oauthAuthError("device code expired before authorization completed", "UZ-AUTH-003");
  }
  return oauthAuthError(oauthErrorDetail(body, `device token exchange failed (HTTP ${status})`));
};

export const pollDeviceToken = (
  fetchFn: FetchImpl,
  cfg: CliOAuthConfig,
  auth: DeviceAuthorizationResponse,
  signal?: AbortSignal,
  sleepFn: SleepFn = defaultSleep,
): Effect.Effect<string, CliError> =>
  Effect.tryPromise({
    try: async (): Promise<string> => {
      let intervalSec = Math.max(1, auth.interval);
      const deadline = Date.now() + auth.expires_in * 1000;
      const tokenUrl = `${trimSlash(cfg.issuer)}/oauth/token`;
      while (Date.now() < deadline) {
        if (signal?.aborted) {
          throw new InterruptedError({ detail: "login canceled", suggestion: RETRY_LOGIN });
        }
        await sleepFn(intervalSec * 1000, signal).catch(() => {
          throw new InterruptedError({ detail: "login canceled", suggestion: RETRY_LOGIN });
        });
        const { status, body } = await postForm(
          fetchFn,
          tokenUrl,
          { grant_type: DEVICE_GRANT_TYPE, client_id: cfg.client_id, device_code: auth.device_code },
          signal,
        );
        const idToken = body["id_token"];
        if (status >= 200 && status < 300 && isString(idToken) && idToken.length > 0) return idToken;
        const outcome = classifyDevicePollError(status, body);
        if (outcome === "pending") continue;
        if (outcome === "slow_down") {
          intervalSec += SLOW_DOWN_INCREMENT_SECONDS;
          continue;
        }
        throw outcome;
      }
      throw oauthAuthError("device code expired before authorization completed", "UZ-AUTH-003");
    },
    catch: (err): CliError =>
      err instanceof AuthError || err instanceof InterruptedError || err instanceof SessionAbortedError
        ? err
        : oauthAuthError(`device login failed: ${err instanceof Error ? err.message : String(err)}`),
  });
