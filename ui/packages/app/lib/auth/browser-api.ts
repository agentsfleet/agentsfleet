import type { ActionResult } from "@/lib/actions/with-token";
import type { BrowserTokenOptions, BrowserTokenSource } from "./browser-token-source";
import { DEFAULT_PROXY_WRITE_TIMEOUT_MS } from "@/lib/api/timeout-defaults";
import { UNCONFIRMED_REQUEST_MESSAGE } from "@/lib/errors";
import {
  beginBrowserAuthHydration,
  getBrowserApiConfig,
  getBrowserTokenSource,
  isAllowedDirectOrigin,
  isBrowserAuthHydrating,
  isDirectBrowserApiEligible,
  registerBrowserTokenSource,
  reloadBrowserApiConfig,
  waitForBrowserTokenSource,
} from "./browser-token-source";

export type DirectProblemFields = {
  detail?: string;
  title?: string;
  error_code?: string;
  user_message?: string;
};

export {
  beginBrowserAuthHydration,
  isAllowedDirectOrigin,
  isDirectBrowserApiEligible,
  registerBrowserTokenSource,
  reloadBrowserApiConfig,
  waitForBrowserTokenSource,
};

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
  const syncSource = activeDirectSourceSync();
  if (!syncSource && !isBrowserAuthHydrating()) return fallback();
  const source = syncSource ?? (await resolveDirectSource());
  const jwt = source ? await readBrowserJwt(source.reader) : null;
  if (!source || !jwt) return fallback();
  try {
    return await parse(await fetchDirectWithRefresh(source, path, init, jwt));
  } catch {
    return { ok: false, error: UNCONFIRMED_REQUEST_MESSAGE };
  }
}

/** Cancels an unused Fetch response body without propagating stream errors. */
export async function cancelResponseBody(res: Response | null): Promise<void> {
  try {
    await res?.body?.cancel();
  } catch {
    // Stream may already be closed or errored.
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
      await cancelResponseBody(res);
      return { ok: true, data: undefined };
    },
  );
}

/** Issues a direct browser -> API raw `fetch`; returns `null` when direct CORS is inactive. */
export async function directRawFetch(path: string, init: RequestInit): Promise<Response | null> {
  const source = await resolveDirectSource();
  const jwt = source ? await readBrowserJwt(source.reader) : null;
  return source && jwt ? fetchDirectWithRefresh(source, path, init, jwt) : null;
}

/** Opens a direct browser -> API SSE `fetch` stream without write timeout; returns `null` when direct CORS is inactive. */
export async function openDirectEventStream(path: string, signal: AbortSignal): Promise<Response | null> {
  const source = await resolveDirectSource();
  const jwt = source ? await readBrowserJwt(source.reader) : null;
  if (!source || !jwt || isAborted(signal)) return null;
  const first = await fetchStream(source.origin, path, signal, jwt);
  if (first.status !== 401 || isAborted(signal)) return first;
  const refreshed = await readBrowserJwt(source.reader, { skipCache: true });
  if (!refreshed || isAborted(signal)) return first;
  await cancelResponseBody(first);
  return fetchStream(source.origin, path, signal, refreshed);
}

function isAborted(signal?: AbortSignal | null): boolean {
  return signal?.aborted === true;
}

function activeDirectSourceSync(): { reader: BrowserTokenSource; origin: string } | null {
  const reader = getBrowserTokenSource();
  const { apiOrigin, appOrigin } = getBrowserApiConfig();
  if (!reader || !apiOrigin || typeof window === "undefined") return null;
  return isAllowedDirectOrigin(window.location.origin, apiOrigin, appOrigin) ? { reader, origin: apiOrigin } : null;
}

async function resolveDirectSource(): Promise<{ reader: BrowserTokenSource; origin: string } | null> {
  const { apiOrigin, appOrigin } = getBrowserApiConfig();
  if (!apiOrigin || typeof window === "undefined") return null;
  if (!isAllowedDirectOrigin(window.location.origin, apiOrigin, appOrigin)) return null;
  const reader = await waitForBrowserTokenSource();
  return reader ? { reader, origin: apiOrigin } : null;
}

async function readBrowserJwt(source: BrowserTokenSource, options?: BrowserTokenOptions): Promise<string | null> {
  try { return await source(options); } catch { return null; }
}

async function fetchDirectWithRefresh(
  source: { reader: BrowserTokenSource; origin: string },
  path: string,
  init: RequestInit,
  jwt: string,
): Promise<Response> {
  const first = await fetchDirect(source.origin, path, init, jwt);
  if (first.status !== 401 || init.signal?.aborted) return first;
  const refreshed = await readBrowserJwt(source.reader, { skipCache: true });
  if (!refreshed || init.signal?.aborted) return first;
  await cancelResponseBody(first);
  return fetchDirect(source.origin, path, init, refreshed);
}

function makeTraceparent(): string {
  const hex = (n: number) => Array.from(crypto.getRandomValues(new Uint8Array(n)), (b) => b.toString(16).padStart(2, "0")).join("");
  return `00-${hex(16)}-${hex(8)}-01`;
}

function fetchDirect(origin: string, path: string, init: RequestInit, jwt: string): Promise<Response> {
  const baseHeaders: Record<string, string> = {
    Authorization: `Bearer ${jwt}`,
    traceparent: makeTraceparent(),
  };
  if (!(typeof FormData !== "undefined" && init.body instanceof FormData)) {
    baseHeaders["Content-Type"] = "application/json";
  }
  return fetch(`${origin}${path}`, {
    ...init,
    signal: init.signal ?? AbortSignal.timeout(DEFAULT_PROXY_WRITE_TIMEOUT_MS),
    headers: { ...baseHeaders, ...init.headers },
  });
}

function fetchStream(origin: string, path: string, signal: AbortSignal, jwt: string): Promise<Response> {
  return fetch(`${origin}${path}`, {
    method: "GET",
    cache: "no-store",
    signal,
    headers: {
      Accept: "text/event-stream",
      Authorization: `Bearer ${jwt}`,
      traceparent: makeTraceparent(),
    },
  });
}
