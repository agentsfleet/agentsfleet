// RFC 8628 Device Authorization Grant helpers for `agentsfleet login --device-auth`.

import type { CliError } from "../../errors/index.ts";
import type { FetchImpl } from "../../lib/http.ts";
import type { CliOAuthConfig, OAuthTokens } from "./login-oauth.ts";

import { Effect } from "effect";
import { AuthError, InterruptedError, SessionAbortedError } from "../../errors/index.ts";
import { isString } from "../../lib/guards.ts";
import {
  OAUTH_SCOPE,
  RETRY_LOGIN,
  extractOAuthTokens,
  oauthAuthError,
  oauthErrorDetail,
  postOAuthForm,
  trimSlash,
} from "./login-oauth.ts";
import { isSafeVerificationUrl } from "./login-oauth-discovery.ts";

export interface DeviceAuthorizationResponse {
  readonly device_code: string;
  readonly user_code: string;
  readonly verification_uri: string;
  readonly verification_uri_complete?: string;
  readonly expires_in: number;
  readonly interval: number;
}

export type SleepFn = (ms: number, signal?: AbortSignal) => Promise<void>;

const DEVICE_GRANT_TYPE = "urn:ietf:params:oauth:grant-type:device_code";
const DEFAULT_POLL_INTERVAL_SECONDS = 5;
const SLOW_DOWN_INCREMENT_SECONDS = 5;
const ERR_DEVICE_CODE_EXPIRED = "UZ-AUTH-003" as const;
const DETAIL_DEVICE_CODE_EXPIRED = "device code expired before authorization completed" as const;

export const deviceVerificationUrl = (
  cfg: CliOAuthConfig,
  userCode: string,
  auth?: Pick<DeviceAuthorizationResponse, "verification_uri" | "verification_uri_complete">,
): string => {
  if (cfg.endpoints?.useProviderDeviceVerification && auth) {
    if (
      auth.verification_uri_complete &&
      isSafeVerificationUrl(auth.verification_uri_complete, cfg.issuer)
    ) {
      return auth.verification_uri_complete;
    }
    if (auth.verification_uri && isSafeVerificationUrl(auth.verification_uri, cfg.issuer)) {
      return auth.verification_uri;
    }
  }
  const params = new URLSearchParams({ user_code: userCode });
  return `${trimSlash(cfg.app_url)}/oauth/device?${params.toString()}`;
};

export const startDeviceAuthorization = (
  fetchFn: FetchImpl,
  cfg: CliOAuthConfig,
  signal?: AbortSignal,
): Effect.Effect<DeviceAuthorizationResponse, AuthError | InterruptedError> =>
  Effect.tryPromise({
    try: () =>
      postOAuthForm(
        fetchFn,
        cfg.endpoints?.deviceAuthorizationEndpoint ??
          `${trimSlash(cfg.issuer)}/oauth/device_authorization`,
        { client_id: cfg.client_id, scope: OAUTH_SCOPE },
        signal,
      ),
    catch: (err) =>
      signal?.aborted
        ? new InterruptedError({ detail: "login canceled", suggestion: RETRY_LOGIN })
        : oauthAuthError(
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

export const pollDeviceToken = (
  fetchFn: FetchImpl,
  cfg: CliOAuthConfig,
  auth: DeviceAuthorizationResponse,
  signal?: AbortSignal,
  sleepFn: SleepFn = defaultSleep,
): Effect.Effect<OAuthTokens, CliError> =>
  Effect.gen(function* () {
    let intervalSec = Math.max(1, auth.interval);
    const deadline = Date.now() + auth.expires_in * 1000;
    const tokenUrl = cfg.endpoints?.tokenEndpoint ?? `${trimSlash(cfg.issuer)}/oauth/token`;
    while (Date.now() < deadline) {
      if (signal?.aborted) {
        return yield* Effect.fail(new InterruptedError({ detail: "login canceled", suggestion: RETRY_LOGIN }));
      }
      yield* Effect.tryPromise({
        try: () => sleepFn(intervalSec * 1000, signal),
        catch: () => new InterruptedError({ detail: "login canceled", suggestion: RETRY_LOGIN }),
      });
      const response = yield* Effect.promise(() =>
        postOAuthForm(
          fetchFn,
          tokenUrl,
          { grant_type: DEVICE_GRANT_TYPE, client_id: cfg.client_id, device_code: auth.device_code },
          signal,
        ).catch(() => null),
      );
      if (response === null) {
        if (signal?.aborted) {
          return yield* Effect.fail(new InterruptedError({ detail: "login canceled", suggestion: RETRY_LOGIN }));
        }
        intervalSec += SLOW_DOWN_INCREMENT_SECONDS;
        continue;
      }
      const tokens = extractOAuthTokens(response.status, response.body);
      if (tokens !== null) return tokens;
      const outcome = classifyDevicePollError(response.status, response.body);
      if (outcome === "pending") continue;
      if (outcome === "slow_down") {
        intervalSec += SLOW_DOWN_INCREMENT_SECONDS;
        continue;
      }
      return yield* Effect.fail(outcome);
    }
    return yield* Effect.fail(oauthAuthError(DETAIL_DEVICE_CODE_EXPIRED, ERR_DEVICE_CODE_EXPIRED));
  });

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
    return oauthAuthError(DETAIL_DEVICE_CODE_EXPIRED, ERR_DEVICE_CODE_EXPIRED);
  }
  if (status === 408 || status === 429 || status >= 500) return "slow_down";
  return oauthAuthError(oauthErrorDetail(body, `device token exchange failed (HTTP ${status})`));
};
