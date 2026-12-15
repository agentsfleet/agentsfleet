import type { ActionResult } from "@/lib/actions/with-token";
import type { BrowserTokenSource } from "./browser-token-source";
import { DEFAULT_PROXY_WRITE_TIMEOUT_MS } from "@/lib/api/timeout-defaults";
import { UNCONFIRMED_REQUEST_MESSAGE } from "@/lib/errors";
import { getBrowserTokenSource, registerBrowserTokenSource } from "./browser-token-source";

export { registerBrowserTokenSource };

export type DirectProblemFields = {
  detail?: string;
  title?: string;
  error_code?: string;
  user_message?: string;
};

const TRACE_ID_BYTES = 16;
const SPAN_ID_BYTES = 8;

/** Narrows an unknown JSON payload to a plain object record without type casts. */
export function readProblemFields(raw: unknown): DirectProblemFields {
  if (!isPlainObject(raw)) return {};
  const str = (key: string) => (typeof raw[key] === "string" ? raw[key] : undefined);
  return {
    user_message: str("user_message"),
    detail: str("detail"),
    title: str("title"),
    error_code: str("error_code"),
  };
}

/** Parses an RFC 7807 `problem+json` response into an `ActionResult` error. */
export async function parseDirectProblem(res: Response): Promise<ActionResult<never>> {
  const raw: unknown = await res.json().catch(() => null);
  const body = readProblemFields(raw);
  return {
    ok: false,
    error: body.user_message ?? body.detail ?? body.title ?? (res.statusText || `HTTP ${res.status}`),
    status: res.status,
    errorCode: body.error_code ?? "UZ-UNKNOWN",
  };
}

/**
 * Core direct browser -> API request helper with synchronous fallback when no
 * Clerk browser session is mounted or when running on a non-canonical origin
 * (such as localhost or a preview deployment targeting a remote API).
 */
export function directRequestOrAction<T>(
  path: string,
  init: RequestInit,
  fallback: () => Promise<ActionResult<T>>,
  parse: (res: Response) => Promise<ActionResult<T>>,
): Promise<ActionResult<T>> {
  const source = activeDirectSource();
  if (!source) return fallback();
  return directRequestWithSource(source.reader, source.origin, path, init, fallback, parse);
}

/**
 * Issues a direct browser -> API JSON request over CORS when a Clerk browser
 * session token is available on a canonical dashboard origin; falls back
 * synchronously to the Server Action otherwise.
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
 * `postSteer` 202/409); returns `null` when direct CORS is inactive so callers
 * fall back to their same-origin route.
 */
export async function directRawFetch(path: string, init: RequestInit): Promise<Response | null> {
  const source = activeDirectSource();
  if (!source) return null;
  const jwt = await readBrowserJwt(source.reader);
  if (!jwt) return null;
  return fetchDirect(source.origin, path, init, jwt);
}

/** Narrows an unknown value to a plain object record without type casts. */
export function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function activeDirectSource(): { reader: BrowserTokenSource; origin: string } | null {
  const reader = getBrowserTokenSource();
  const origin = process.env.NEXT_PUBLIC_API_URL?.trim().replace(/\/+$/, "");
  if (!reader || !origin || typeof window === "undefined") return null;
  if (!isAllowedDirectOrigin(window.location.origin, origin, process.env.NEXT_PUBLIC_APP_URL)) return null;
  return { reader, origin };
}

/** Returns true when `pageOrigin` is permitted to issue direct CORS calls to `apiOrigin`. */
export function isAllowedDirectOrigin(pageOrigin: string, apiOrigin: string, explicitAppOrigin?: string): boolean {
  if (pageOrigin === apiOrigin) return true;
  const explicit = explicitAppOrigin?.trim().replace(/\/+$/, "");
  if (explicit && pageOrigin === explicit) return true;
  try {
    const pageUrl = new URL(pageOrigin);
    const apiUrl = new URL(apiOrigin);
    return pageUrl.protocol === apiUrl.protocol
      && /^api[.-]/.test(apiUrl.hostname)
      && pageUrl.hostname === apiUrl.hostname.replace(/^api([.-])/, "app$1");
  } catch {
    return false;
  }
}

async function readBrowserJwt(source: BrowserTokenSource): Promise<string | null> {
  try {
    return await source();
  } catch {
    return null;
  }
}

function randomHex(byteLength: number): string {
  return Array.from(crypto.getRandomValues(new Uint8Array(byteLength)), (b) => b.toString(16).padStart(2, "0")).join("");
}

function newBrowserTraceparent(): string {
  return `00-${randomHex(TRACE_ID_BYTES)}-${randomHex(SPAN_ID_BYTES)}-01`;
}

async function fetchDirect(origin: string, path: string, init: RequestInit, jwt: string): Promise<Response> {
  return fetch(`${origin}${path}`, {
    ...init,
    signal: init.signal ?? AbortSignal.timeout(DEFAULT_PROXY_WRITE_TIMEOUT_MS),
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${jwt}`,
      traceparent: newBrowserTraceparent(),
      ...init.headers,
    },
  });
}

async function directRequestWithSource<T>(
  source: BrowserTokenSource,
  origin: string,
  path: string,
  init: RequestInit,
  fallback: () => Promise<ActionResult<T>>,
  parse: (res: Response) => Promise<ActionResult<T>>,
): Promise<ActionResult<T>> {
  const jwt = await readBrowserJwt(source);
  if (!jwt) return fallback();
  try {
    return await parse(await fetchDirect(origin, path, init, jwt));
  } catch {
    return { ok: false, error: UNCONFIRMED_REQUEST_MESSAGE };
  }
}
