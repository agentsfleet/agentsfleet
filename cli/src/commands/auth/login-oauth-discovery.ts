// OpenID Connect discovery (`/.well-known/openid-configuration`) for the CLI.
//
// Lets `agentsfleet login`, refresh, and `agentsfleet logout` follow any
// standard OIDC provider (such as self-hosted Rauthy at `/oidc/*`) while
// falling back to Clerk's `/oauth/*` paths when discovery is unavailable.

import type { FetchImpl } from "../../lib/http.ts";

import { HTTP_METHOD } from "../../constants/http-method.ts";
import { isRecord, isString } from "../../lib/guards.ts";
import {
  MAX_OAUTH_RESPONSE_BYTES,
  OAUTH_REQUEST_TIMEOUT_MS,
  isSafeEndpointUrl,
  readBoundedText,
  trimSlash,
} from "./login-oauth.ts";

export interface OidcEndpoints {
  readonly authorizationEndpoint: string;
  readonly tokenEndpoint: string;
  readonly deviceAuthorizationEndpoint: string;
  readonly revocationEndpoint: string;
  readonly useProviderDeviceVerification: boolean;
}

export const defaultOidcEndpoints = (issuer: string): OidcEndpoints => {
  const base = trimSlash(issuer);
  return {
    authorizationEndpoint: `${base}/oauth/authorize`,
    tokenEndpoint: `${base}/oauth/token`,
    deviceAuthorizationEndpoint: `${base}/oauth/device_authorization`,
    revocationEndpoint: `${base}/oauth/token/revoke`,
    useProviderDeviceVerification: false,
  };
};

export const isSafeVerificationUrl = (raw: string): boolean => {
  try {
    const parsed = new URL(raw);
    if (parsed.username || parsed.password) return false;
    if (parsed.protocol === "https:") return true;
    return (
      parsed.protocol === "http:" &&
      (parsed.hostname === "localhost" ||
        parsed.hostname === "127.0.0.1" ||
        parsed.hostname === "[::1]")
    );
  } catch {
    return false;
  }
};

const safeDiscoveredEndpoint = (value: unknown): string | null => {
  if (!isString(value)) return null;
  const trimmed = trimSlash(value.trim());
  return trimmed.length > 0 && isSafeEndpointUrl(trimmed) ? trimmed : null;
};

export const discoverOidcEndpoints = async (
  fetchFn: FetchImpl,
  issuer: string,
  signal?: AbortSignal,
): Promise<OidcEndpoints> => {
  const fallback = defaultOidcEndpoints(issuer);
  if (!isSafeEndpointUrl(issuer)) return fallback;

  const url = `${trimSlash(issuer)}/.well-known/openid-configuration`;
  const timeout = AbortSignal.timeout(OAUTH_REQUEST_TIMEOUT_MS);
  const requestSignal = signal ? AbortSignal.any([signal, timeout]) : timeout;

  try {
    const response = await fetchFn(url, {
      method: HTTP_METHOD.get,
      headers: { Accept: "application/json" },
      redirect: "error",
      signal: requestSignal,
    });
    if (!response.ok) return fallback;
    const text = await readBoundedText(response, MAX_OAUTH_RESPONSE_BYTES);
    const parsed: unknown = JSON.parse(text);
    if (!isRecord(parsed)) return fallback;

    const authorizationEndpoint =
      safeDiscoveredEndpoint(parsed["authorization_endpoint"]) ??
      fallback.authorizationEndpoint;
    const tokenEndpoint =
      safeDiscoveredEndpoint(parsed["token_endpoint"]) ?? fallback.tokenEndpoint;
    const discoveredDevice = safeDiscoveredEndpoint(parsed["device_authorization_endpoint"]);
    const deviceAuthorizationEndpoint =
      discoveredDevice ?? fallback.deviceAuthorizationEndpoint;
    const revocationEndpoint =
      safeDiscoveredEndpoint(parsed["revocation_endpoint"]) ??
      fallback.revocationEndpoint;
    const useProviderDeviceVerification =
      discoveredDevice !== null &&
      !discoveredDevice.endsWith("/oauth/device_authorization");

    return {
      authorizationEndpoint,
      tokenEndpoint,
      deviceAuthorizationEndpoint,
      revocationEndpoint,
      useProviderDeviceVerification,
    };
  } catch {
    return fallback;
  }
};
