import { z } from "zod";
import { cookies } from "next/headers";
import { credential } from "@/lib/auth/credential";
import { startConnect } from "@/lib/api/connectors";
import { proxyWriteTimeoutMs } from "@/lib/api/timeouts";
import {
  appsSettingsHref,
  CONNECTOR_COMPLETION_PATH,
  CONNECTOR_RETURN_COOKIE,
} from "@/lib/connectors/completion";
import { withServerSpan } from "@/lib/telemetry/otlp";

type Params = { params: Promise<{ provider: string }> };

const PROVIDER_ID_PATTERN = /^[a-z][a-z0-9_-]{0,63}$/;
const REDIRECT_STATUS = 302;
const INVALID_REQUEST_STATUS = 400;
const FORBIDDEN_STATUS = 403;

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

/**
 * Direct HTTP `302` OAuth start route. Eliminates the extra Next.js Server
 * Action POST round-trip while enforcing same-origin navigation (`Sec-Fetch-Site`)
 * so cross-site top-level GET navigations cannot trigger connector OAuth flows.
 */
export async function GET(req: Request, { params }: Params): Promise<Response> {
  const fetchSite = req.headers.get("sec-fetch-site");
  if (fetchSite && fetchSite !== "same-origin" && fetchSite !== "none") {
    return Response.json({ error: "Cross-site connect start refused" }, { status: FORBIDDEN_STATUS });
  }
  const { provider } = await params;
  if (!PROVIDER_ID_PATTERN.test(provider)) {
    return Response.json({ error: "Invalid connector provider" }, { status: INVALID_REQUEST_STATUS });
  }
  const url = new URL(req.url);
  const rawWorkspace = url.searchParams.get("workspace_id")?.trim() ?? "";
  let workspaceId: string | undefined;
  if (rawWorkspace) {
    if (!z.uuidv7().safeParse(rawWorkspace).success) {
      return Response.json({ error: "Invalid workspace" }, { status: INVALID_REQUEST_STATUS });
    }
    workspaceId = rawWorkspace;
  }
  const returnPath = appsSettingsHref(workspaceId);
  const token = await credential();
  if (!token) {
    return failureRedirect(req.url, "session", returnPath);
  }
  const signal = AbortSignal.any([req.signal, AbortSignal.timeout(proxyWriteTimeoutMs())]);
  try {
    const started = await withServerSpan(
      "connector.oauth.start",
      { "connector.provider": provider },
      (traceparent) => startConnect(provider, token, { workspaceId, traceparent, signal }),
    );
    (await cookies()).set(`${CONNECTOR_RETURN_COOKIE}${provider}`, returnPath, {
      httpOnly: true,
      secure: process.env.NODE_ENV === "production",
      sameSite: "lax",
      path: "/",
    });
    return Response.redirect(started.install_url, REDIRECT_STATUS);
  } catch {
    return failureRedirect(req.url, "unavailable", returnPath);
  }
}

function failureRedirect(requestUrl: string, reason: "session" | "unavailable", returnTo: string): Response {
  const landing = new URL(CONNECTOR_COMPLETION_PATH, requestUrl);
  landing.searchParams.set("reason", reason);
  landing.searchParams.set("return_to", returnTo);
  return Response.redirect(landing, REDIRECT_STATUS);
}
