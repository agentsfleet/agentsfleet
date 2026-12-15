import type { ActionResult } from "@/lib/actions/with-token";
import type { BrowserTokenSource } from "./browser-token-source";
import { UNCONFIRMED_REQUEST_MESSAGE } from "@/lib/errors";
import { getBrowserTokenSource, registerBrowserTokenSource } from "./browser-token-source";

export { registerBrowserTokenSource };

export type DirectProblemBody = {
  detail?: string;
  title?: string;
  error_code?: string;
  request_id?: string;
  user_message?: string;
};

const TRACE_ID_HEX_LEN = 32;
const SPAN_ID_HEX_LEN = 16;
const HEX_ALPHABET = "0123456789abcdef";

function randomHex(length: number): string {
  const bytes = new Uint8Array(length);
  crypto.getRandomValues(bytes);
  let out = "";
  for (const byte of bytes) out += HEX_ALPHABET[byte % HEX_ALPHABET.length];
  return out;
}

function newBrowserTraceparent(): string {
  return `00-${randomHex(TRACE_ID_HEX_LEN)}-${randomHex(SPAN_ID_HEX_LEN)}-01`;
}

function browserApiOrigin(): string {
  const value = process.env.NEXT_PUBLIC_API_URL;
  if (!value) throw new Error("NEXT_PUBLIC_API_URL is unset");
  return value.replace(/\/+$/, "");
}

async function readBrowserJwt(source: BrowserTokenSource): Promise<string | null> {
  try {
    return await source();
  } catch {
    return null;
  }
}

async function fetchDirect(path: string, init: RequestInit, jwt: string): Promise<Response> {
  const origin = browserApiOrigin();
  return fetch(`${origin}${path}`, {
    ...init,
    credentials: "include",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${jwt}`,
      traceparent: newBrowserTraceparent(),
      ...init.headers,
    },
  });
}

/** Parses an RFC 7807 `problem+json` response into an `ActionResult` error. */
export async function parseDirectProblem(res: Response): Promise<ActionResult<never>> {
  const body = (await res.json().catch(() => ({}))) as DirectProblemBody;
  return {
    ok: false,
    error: body.user_message ?? body.detail ?? body.title ?? (res.statusText || `HTTP ${res.status}`),
    status: res.status,
    errorCode: body.error_code ?? "UZ-UNKNOWN",
  };
}

/**
 * Core direct browser -> API request helper with synchronous fallback when no
 * Clerk browser session is mounted. Keeps token handling strictly inside this
 * module while letting domain helpers parse their own responses.
 */
export function directRequestOrAction<T>(
  path: string,
  init: RequestInit,
  fallback: () => Promise<ActionResult<T>>,
  parse: (res: Response) => Promise<ActionResult<T>>,
): Promise<ActionResult<T>> {
  const source = getBrowserTokenSource();
  if (!source) return fallback();
  return directRequestWithSource(source, path, init, fallback, parse);
}

async function directRequestWithSource<T>(
  source: BrowserTokenSource,
  path: string,
  init: RequestInit,
  fallback: () => Promise<ActionResult<T>>,
  parse: (res: Response) => Promise<ActionResult<T>>,
): Promise<ActionResult<T>> {
  const jwt = await readBrowserJwt(source);
  if (!jwt) return fallback();
  try {
    return await parse(await fetchDirect(path, init, jwt));
  } catch {
    return { ok: false, error: UNCONFIRMED_REQUEST_MESSAGE };
  }
}

/**
 * Issues a direct browser -> API JSON request over Cloudflare + CORS when a
 * Clerk browser session token is available; falls back synchronously to the
 * Server Action when no browser session is active.
 */
export function directJsonOrAction<T>(
  path: string,
  init: RequestInit,
  fallback: () => Promise<ActionResult<T>>,
): Promise<ActionResult<T>> {
  return directRequestOrAction(path, init, fallback, async (res) => {
    if (res.status === 204) return { ok: true, data: undefined as T };
    if (!res.ok) return parseDirectProblem(res);
    return { ok: true, data: (await res.json()) as T };
  });
}

/**
 * Issues a direct browser -> API raw `fetch` (for custom status handlers like
 * `postSteer` 202/409); returns `null` when no browser session token is active
 * so callers fall back to their same-origin route.
 */
export async function directRawFetch(path: string, init: RequestInit): Promise<Response | null> {
  const source = getBrowserTokenSource();
  if (!source) return null;
  const jwt = await readBrowserJwt(source);
  if (!jwt) return null;
  return fetchDirect(path, init, jwt);
}

/** Direct browser -> API MCP server probe mapping `{ ok }` to `{ connected }`. */
export function probeMcpDirectOrAction(
  workspaceId: string,
  serverId: string,
  fallback: () => Promise<ActionResult<{ connected: boolean }>>,
): Promise<ActionResult<{ connected: boolean }>> {
  const path = `/v1/workspaces/${encodeURIComponent(workspaceId)}/mcp-servers/${encodeURIComponent(serverId)}/probe`;
  return directRequestOrAction(path, { method: "POST" }, fallback, async (res) => {
    if (!res.ok) return parseDirectProblem(res);
    const body = (await res.json()) as { ok: boolean };
    return { ok: true, data: { connected: Boolean(body.ok) } };
  });
}
