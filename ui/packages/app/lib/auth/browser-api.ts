import type { ActionResult } from "@/lib/actions/with-token";
import type { DirectTarget } from "./browser-token-source";
import { UNCONFIRMED_REQUEST_MESSAGE } from "@/lib/errors";
import { refusalText, type Refusal } from "@/lib/api/refusal";
import {
  directTargetWhenSignedIn,
  isAllowedDirectOrigin,
  isBrowserAuthHydrating,
  isDirectBrowserApiEligible,
  readDirectTargetSync,
  registerBrowserTokenSource,
  reloadBrowserApiConfig,
  waitForDirectTarget,
} from "./browser-token-source";

export {
  isAllowedDirectOrigin,
  isDirectBrowserApiEligible,
  registerBrowserTokenSource,
  reloadBrowserApiConfig,
};

/** Narrows an unknown value to a plain object record without type casts. */
export function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Narrows an unknown JSON payload to a plain object record without type casts. */
export function readProblemFields(raw: unknown): Refusal {
  if (!isPlainObject(raw)) return {};
  const str = (key: string) => (typeof raw[key] === "string" ? raw[key] : undefined);
  return { user_message: str("user_message"), detail: str("detail"), title: str("title"), error_code: str("error_code") };
}

/** Parses an RFC 7807 `problem+json` response into an `ActionResult` error. */
export async function parseDirectProblem(res: Response): Promise<ActionResult<never>> {
  const body = readProblemFields(await res.json().catch(() => null));
  return {
    ok: false,
    error: refusalText(body) ?? (res.statusText || `HTTP ${res.status}`),
    status: res.status,
    errorCode: body.error_code ?? "UZ-UNKNOWN",
  };
}

/** Cancels an unused Fetch response body without propagating stream errors. */
export async function cancelResponseBody(res: Response | null): Promise<void> {
  try { await res?.body?.cancel(); } catch { /* stream already closed */ }
}

/** Core direct browser -> API request helper with synchronous Server Action fallback. */
export async function directRequestOrAction<T>(
  path: string,
  init: RequestInit,
  fallback: () => Promise<ActionResult<T>>,
  parse: (res: Response) => Promise<ActionResult<T>>,
): Promise<ActionResult<T>> {
  const sync = readDirectTargetSync();
  if (!sync && !isBrowserAuthHydrating()) return fallback();
  const target = sync ?? (await waitForDirectTarget());
  const jwt = target ? await target.getToken() : null;
  if (!target || !jwt) return fallback();
  try {
    return await parse(await sendWithRefresh(target, path, init, jwt));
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
      await cancelResponseBody(res);
      return { ok: true, data: undefined };
    },
  );
}

/** Issues a direct browser -> API raw `fetch`; returns `null` when direct CORS is inactive. */
export async function directRawFetch(path: string, init: RequestInit): Promise<Response | null> {
  return sendDirect(await waitForDirectTarget(), path, init);
}

/** Sends files, which only the direct route carries, so it waits for sign-in to
 * load however long that takes. `null` when there is no direct session, or when
 * the caller cancelled first. */
export async function directFilesFetch(path: string, init: RequestInit & { signal: AbortSignal }): Promise<Response | null> {
  return sendDirect(await directTargetWhenSignedIn(init.signal), path, init);
}

async function sendDirect(target: DirectTarget | null, path: string, init: RequestInit): Promise<Response | null> {
  const jwt = target ? await target.getToken() : null;
  return target && jwt && !init.signal?.aborted ? sendWithRefresh(target, path, init, jwt) : null;
}

async function sendWithRefresh(target: DirectTarget, path: string, init: RequestInit, jwt: string): Promise<Response> {
  const first = await fetchDirect(target.origin, path, init, jwt);
  if (first.status !== 401 || init.signal?.aborted) return first;
  const refreshed = await target.getToken({ skipCache: true });
  if (!refreshed || init.signal?.aborted) return first;
  await cancelResponseBody(first);
  return fetchDirect(target.origin, path, init, refreshed);
}

function fetchDirect(origin: string, path: string, init: RequestInit, jwt: string): Promise<Response> {
  const hex = (n: number) => Array.from(crypto.getRandomValues(new Uint8Array(n)), (b) => b.toString(16).padStart(2, "0")).join("");
  const headers = new Headers({ Authorization: `Bearer ${jwt}`, traceparent: `00-${hex(16)}-${hex(8)}-01` });
  if (init.body !== undefined && !(typeof FormData !== "undefined" && init.body instanceof FormData)) {
    headers.set("Content-Type", "application/json");
  }
  if (init.headers !== undefined) {
    new Headers(init.headers).forEach((value, key) => headers.set(key, value));
  }
  return fetch(`${origin}${path}`, { ...init, headers });
}
