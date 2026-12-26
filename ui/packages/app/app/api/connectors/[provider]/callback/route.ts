import { cookies } from "next/headers";
import { credential } from "@/lib/auth/credential";
import { requireApiOrigin } from "@/lib/api/client";
import { withServerSpan } from "@/lib/telemetry/otlp";
import {
  CONNECTOR_COMPLETION_PATH,
  CONNECTOR_RETURN_COOKIE, connectorReturnPath,
  type CONNECTOR_FAILURE_COPY,
} from "@/lib/connectors/completion";

type Params = { params: Promise<{ provider: string }> };
type FailureReason = keyof typeof CONNECTOR_FAILURE_COPY;

const PROVIDER_ID_PATTERN = /^[a-z][a-z0-9_-]{0,63}$/;
const COMPLETE_PATH_PREFIX = "/v1/connectors/";
const COMPLETE_PATH_SUFFIX = "/callback";
const AUTHORIZATION_HEADER = "Authorization";
const CONTENT_TYPE_HEADER = "Content-Type";
const JSON_CONTENT_TYPE = "application/json";
const BEARER_PREFIX = "Bearer ";
const PUSHOVER_USER_KEY_PARAM = "pushover_user_key";
const PUSHOVER_UNSUBSCRIBED_PARAM = "pushover_unsubscribed";
const PROVIDER_DENIAL_CODES = new Set(["access_denied", "denied"]);
const REDIRECT_STATUS = 302;
const INVALID_PROVIDER_STATUS = 400;
const STATE_REFUSED_STATUS = 400;

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

// Only the backend verifies state, consumes its nonce and persists the grant.
// A failure always starts a fresh flow; this relay never retries a spent code.
export async function GET(req: Request, { params }: Params): Promise<Response> {
  const { provider } = await params;
  if (!PROVIDER_ID_PATTERN.test(provider)) {
    return Response.json({ error: "Invalid connector provider" }, { status: INVALID_PROVIDER_STATUS });
  }
  try {
    return await relay(req, provider, req.signal);
  } catch {
    return failed(req, provider, "unavailable");
  }
}

async function relay(req: Request, provider: string, signal: AbortSignal): Promise<Response> {
  const token = await credential();
  // A late credential answer must not redeem a code after the recovery page.
  signal.throwIfAborted();
  if (!token) return failed(req, provider, "session");
  const incoming = new URL(req.url);
  const [providerError, repeatedError] = incoming.searchParams.getAll("error");
  if (providerError !== undefined) {
    return failed(req, provider, repeatedError === undefined && PROVIDER_DENIAL_CODES.has(providerError) ? "denied" : "unavailable");
  }
  const upstream = new URL(`${COMPLETE_PATH_PREFIX}${provider}${COMPLETE_PATH_SUFFIX}`, requireApiOrigin());
  const forwardParams = new URLSearchParams(incoming.searchParams);
  const userKey = forwardParams.get(PUSHOVER_USER_KEY_PARAM);
  const unsubscribedRaw = forwardParams.get(PUSHOVER_UNSUBSCRIBED_PARAM);
  // Keep pushover_user_key out of the upstream URL query so proxy/access logs never record it.
  forwardParams.delete(PUSHOVER_USER_KEY_PARAM);
  forwardParams.delete(PUSHOVER_UNSUBSCRIBED_PARAM);
  upstream.search = forwardParams.toString();

  const bodyPayload: { pushover_user_key?: string; pushover_unsubscribed?: boolean } = {};
  if (userKey !== null) bodyPayload.pushover_user_key = userKey;
  if (unsubscribedRaw === "1" || unsubscribedRaw === "true") bodyPayload.pushover_unsubscribed = true;
  const hasJsonBody = Object.keys(bodyPayload).length > 0;

  const response = await withServerSpan(
    "connector.oauth.callback",
    { "connector.provider": provider },
    async (traceparent, recordAttr) => {
      const headers: Record<string, string> = {
        [AUTHORIZATION_HEADER]: `${BEARER_PREFIX}${token}`,
        traceparent,
      };
      if (hasJsonBody) headers[CONTENT_TYPE_HEADER] = JSON_CONTENT_TYPE;
      const res = await fetch(upstream, {
        ...(hasJsonBody ? { body: JSON.stringify(bodyPayload) } : {}),
        headers,
        method: "POST", redirect: "manual", signal,
      });
      recordAttr("http.response.status_code", res.status);
      return res;
    },
  );
  // The body is never shown or logged. Vendor bodies can contain secrets.
  await response.body?.cancel();
  signal.throwIfAborted();
  if (response.status !== REDIRECT_STATUS) {
    return failed(req, provider, response.status === STATE_REFUSED_STATUS ? "expired" : "unavailable");
  }
  return completed(req, provider, response.headers.get("location"));
}

async function failed(req: Request, provider: string, reason: FailureReason): Promise<Response> {
  const jar = await cookies();
  const name = `${CONNECTOR_RETURN_COOKIE}${provider}`;
  const destination = connectorReturnPath(jar.get(name)?.value);
  jar.delete(name);
  const landing = new URL(CONNECTOR_COMPLETION_PATH, req.url);
  landing.searchParams.set("reason", reason);
  if (destination) landing.searchParams.set("return_to", destination);
  return Response.redirect(landing, REDIRECT_STATUS);
}

async function completed(req: Request, provider: string, location: string | null): Promise<Response> {
  const destination = location ? new URL(location, req.url) : null;
  if (!destination || destination.origin !== new URL(req.url).origin
      || !connectorReturnPath(destination.pathname)) {
    return failed(req, provider, "unavailable");
  }
  const jar = await cookies();
  const name = `${CONNECTOR_RETURN_COOKIE}${provider}`;
  const savedReturn = connectorReturnPath(jar.get(name)?.value);
  jar.delete(name);
  const landing = savedReturn ? new URL(savedReturn, req.url) : destination;
  if (!savedReturn) landing.search = "";
  // Point to the confirmed provider, discarding all upstream query and fragment data.
  landing.hash = `app-${provider}`;
  return Response.redirect(landing, REDIRECT_STATUS);
}
