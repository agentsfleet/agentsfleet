import type { ActionResult } from "@/lib/actions/with-token";
import type { BrowserTokenSource } from "./browser-token-source";
import { DEFAULT_PROXY_WRITE_TIMEOUT_MS } from "@/lib/api/timeout-defaults";
import { UNCONFIRMED_REQUEST_MESSAGE } from "@/lib/errors";
import {
  getBrowserApiConfig,
  getBrowserTokenSource,
  isAllowedDirectOrigin,
  registerBrowserTokenSource,
  reloadBrowserApiConfig,
} from "./browser-token-source";

export type DirectProblemFields = {
  detail?: string;
  title?: string;
  error_code?: string;
  user_message?: string;
};

export { isAllowedDirectOrigin, registerBrowserTokenSource, reloadBrowserApiConfig };

/** Narrows an unknown value to a plain object record without type casts. */
export function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Narrows an unknown JSON payload to a plain object record without type casts. */
export function readProblemFields(raw: unknown): DirectProblemFields {
  if (!isPlainObject(raw)) return {};
  const str = (key: string) => (typeof raw[key] === "string" ? raw[key] : undefined);
  return { user_message: str("user_message"), detail: str("detail"), title: str("title"), error_code: str("error_code") };
}

/** Parses an RFC 7807 `problem+json` response into an `ActionResult` error. */
export async function parseDirectProblem(res: Response): Promise<ActionResult<never>> {
  const body = readProblemFields(await res.json().catch(() => null));
  return {
    ok: false,
    error: body.user_message ?? body.detail ?? body.title ?? (res.statusText || `HTTP ${res.status}`),
    status: res.status,
    errorCode: body.error_code ?? "UZ-UNKNOWN",
  };
}

/** Core direct browser -> API request helper with synchronous Server Action fallback. */
export async function directRequestOrAction<T>(
  path: string,
  init: RequestInit,
  fallback: () => Promise<ActionResult<T>>,
  parse: (res: Response) => Promise<ActionResult<T>>,
): Promise<ActionResult<T>> {
  const source = activeDirectSource();
  const jwt = source ? await readBrowserJwt(source.reader) : null;
  if (!source || !jwt) return fallback();
  try {
    return await parse(await fetchDirect(source.origin, path, init, jwt));
  } catch {
    return { ok: false, error: UNCONFIRMED_REQUEST_MESSAGE };
  }
}

/** Issues a direct browser -> API mutation whose 2xx body is unused (`DELETE` / `PATCH`). */
export function directVoidOrAction(
  path: string,
  init: RequestInit,
  fallback: () => Promise<ActionResult<unknown>>,
): Promise<ActionResult<void>> {
  return directRequestOrAction(
    path,
    init,
    () => fallback().then((res): ActionResult<void> => (res.ok ? { ok: true, data: undefined } : res)),
    async (res) => {
      if (!res.ok) return parseDirectProblem(res);
      await res.body?.cancel().catch(() => undefined);
      return { ok: true, data: undefined };
    },
  );
}

/** Issues a direct browser -> API raw `fetch`; returns `null` when direct CORS is inactive. */
export async function directRawFetch(path: string, init: RequestInit): Promise<Response | null> {
  const source = activeDirectSource();
  const jwt = source ? await readBrowserJwt(source.reader) : null;
  return source && jwt ? fetchDirect(source.origin, path, init, jwt) : null;
}

function activeDirectSource(): { reader: BrowserTokenSource; origin: string } | null {
  const reader = getBrowserTokenSource();
  const { apiOrigin, appOrigin } = getBrowserApiConfig();
  if (!reader || !apiOrigin || typeof window === "undefined") return null;
  return isAllowedDirectOrigin(window.location.origin, apiOrigin, appOrigin) ? { reader, origin: apiOrigin } : null;
}

async function readBrowserJwt(source: BrowserTokenSource): Promise<string | null> {
  try { return await source(); } catch { return null; }
}

function fetchDirect(origin: string, path: string, init: RequestInit, jwt: string): Promise<Response> {
  const hex = (n: number) => Array.from(crypto.getRandomValues(new Uint8Array(n)), (b) => b.toString(16).padStart(2, "0")).join("");
  return fetch(`${origin}${path}`, {
    ...init,
    signal: init.signal ?? AbortSignal.timeout(DEFAULT_PROXY_WRITE_TIMEOUT_MS),
    headers: { "Content-Type": "application/json", Authorization: `Bearer ${jwt}`, traceparent: `00-${hex(16)}-${hex(8)}-01`, ...init.headers },
  });
}
