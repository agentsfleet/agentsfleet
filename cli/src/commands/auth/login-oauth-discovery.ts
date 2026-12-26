// OpenID Connect discovery (`/.well-known/openid-configuration`) for the CLI.
//
// Lets `agentsfleet login`, refresh, and `agentsfleet logout` follow any
// standard OIDC provider (such as self-hosted Rauthy at `/oidc/*`) while
// falling back to Clerk's `/oauth/*` paths when discovery is unavailable.

import type { FetchImpl } from "../../lib/http.ts";

import { HTTP_METHOD } from "../../constants/http-method.ts";
import { isRecord, isString } from "../../lib/guards.ts";
import { isSafeEndpointUrl } from "./login-oauth-endpoint.ts";
import {
  MAX_OAUTH_RESPONSE_BYTES,
  OAUTH_REQUEST_TIMEOUT_MS,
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

export const isSameOriginEndpoint = (candidate: string, issuer: string): boolean => {
  if (!isSafeEndpointUrl(candidate) || !isSafeEndpointUrl(issuer)) return false;
  return new URL(candidate).origin === new URL(issuer).origin;
};

export const isSafeVerificationUrl = (raw: string, issuer: string): boolean => {
  if (!isSafeEndpointUrl(issuer)) return false;
  try {
    const parsed = new URL(raw);
    return !parsed.username && !parsed.password && parsed.origin === new URL(issuer).origin;
  } catch {
    return false;
  }
};

export const discoverOidcEndpoints = async (
  fetchFn: FetchImpl,
  issuer: string,
  signal?: AbortSignal,
): Promise<OidcEndpoints> => {
  const fallback = defaultOidcEndpoints(issuer);
  if (!isSafeEndpointUrl(issuer)) return fallback;

  const expectedIssuer = trimSlash(issuer);
  const url = `${expectedIssuer}/.well-known/openid-configuration`;
  const timeout = AbortSignal.timeout(OAUTH_REQUEST_TIMEOUT_MS);
  const requestSignal = signal ? AbortSignal.any([signal, timeout]) : timeout;

  try {
    const response = await fetchFn(url, {
      method: HTTP_METHOD.get,
      headers: { Accept: "application/json" },
      redirect: "error",
      signal: requestSignal,
    });
    if (!response.ok) {
      await response.body?.cancel();
      return fallback;
    }
    const text = await readBoundedText(response, MAX_OAUTH_RESPONSE_BYTES);
    return parseDiscoveredEndpoints(JSON.parse(text), expectedIssuer, fallback);
  } catch {
    return fallback;
  }
};

const parseDiscoveredEndpoints = (
  parsed: unknown,
  expectedIssuer: string,
  fallback: OidcEndpoints,
): OidcEndpoints => {
  if (!isRecord(parsed)) return fallback;
  const discoveredIssuer = parsed["issuer"];
  if (!isString(discoveredIssuer) || trimSlash(discoveredIssuer.trim()) !== expectedIssuer) {
    return fallback;
  }

  const authorizationEndpoint =
    safeDiscoveredEndpoint(parsed["authorization_endpoint"], expectedIssuer) ??
    fallback.authorizationEndpoint;
  const tokenEndpoint =
    safeDiscoveredEndpoint(parsed["token_endpoint"], expectedIssuer) ?? fallback.tokenEndpoint;
  const discoveredDevice = safeDiscoveredEndpoint(
    parsed["device_authorization_endpoint"],
    expectedIssuer,
  );
  const deviceAuthorizationEndpoint = discoveredDevice ?? fallback.deviceAuthorizationEndpoint;
  const revocationEndpoint =
    safeDiscoveredEndpoint(parsed["revocation_endpoint"], expectedIssuer) ??
    fallback.revocationEndpoint;
  const useProviderDeviceVerification =
    discoveredDevice !== null && discoveredDevice !== fallback.deviceAuthorizationEndpoint;

  return {
    authorizationEndpoint,
    tokenEndpoint,
    deviceAuthorizationEndpoint,
    revocationEndpoint,
    useProviderDeviceVerification,
  };
};

const safeDiscoveredEndpoint = (value: unknown, issuer: string): string | null => {
  if (!isString(value)) return null;
  const trimmed = trimSlash(value.trim());
  return trimmed.length > 0 && isSameOriginEndpoint(trimmed, issuer) ? trimmed : null;
};
