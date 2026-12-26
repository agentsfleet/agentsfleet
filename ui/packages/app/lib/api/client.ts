import { ApiError, HTTP_STATUS_REQUEST_TIMEOUT, RETRY_CODE_TIMEOUT, RequestCancelledError } from "./errors";
import { recordWorkspaceFetchForAcceptance } from "../acceptance/workspace-fetch-audit";
import { withServerSpan } from "../telemetry/otlp";

// Full backend origin — used for display URLs (webhooks) and server-side fetches.
// No fallback on purpose: a silent api-dev default once pointed env-less
// worktrees at the shared dev backend. Production code refuses to guess;
// test lanes declare their target (vitest.setup.ts, playwright configs).
export function requireApiOrigin(): string {
  const value = process.env.NEXT_PUBLIC_API_URL;
  if (!value) {
    throw new Error(
      "NEXT_PUBLIC_API_URL is unset — refusing to guess a backend. " +
        "Run provision-env-1password and set AGENTSFLEET_UI_ENV_FILE " +
        "to ~/.config/agentsfleet/ui.env.local.",
    );
  }
  return value;
}
export const API_ORIGIN = requireApiOrigin();

// BASE for fetch calls. On the server we hit the backend directly (no CORS).
// In the browser we go through the same-origin `/backend` proxy configured in
// next.config.ts `rewrites` — browser never sees a cross-origin request.
export const BASE = typeof window === "undefined" ? API_ORIGIN : "/backend";

/** The HTTP methods the transport and its callers name. */
export const HTTP_METHOD = {
  GET: "GET",
  HEAD: "HEAD",
  PUT: "PUT",
  DELETE: "DELETE",
} as const;

/**
 * Parses a `Retry-After` header value into milliseconds. Honors the
 * delta-seconds form (e.g., `Retry-After: 30`); the HTTP-date form is
 * rare for our APIs and is ignored (callers fall back to exponential
 * backoff). Mirrors the CLI parser at `cli/src/lib/http.js`.
 */
const MS_PER_SECOND = 1000;

// W3C Trace Context field widths, in hex characters. `agentsfleetd` parses
// incoming `traceparent` in `afd_api/src/router/trace.rs` and links server
// spans directly under the originating request trace in Grafana Tempo.
const TRACE_ID_HEX_LEN = 32;
const SPAN_ID_HEX_LEN = 16;
const TRACEPARENT_VERSION = "00";
const TRACEPARENT_SAMPLED = "01";
const HEADER_TRACEPARENT = "traceparent";
const HEX_ALPHABET = "0123456789abcdef";
const UUID_SEGMENT = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const PARAMETERIZED_PARENTS = new Set([
  "tenants",
  "workspaces",
  "fleets",
  "secrets",
  "memories",
  "api-keys",
  "approvals",
  "turns",
  "schedules",
  "mcp-servers",
  "durable_tasks",
  "connectors",
  "members",
  "invites",
  "models",
]);
const FIXED_CHILD_SEGMENTS = new Set(["connect", "callback", "events", "default", "stream", "me"]);

function randomHex(length: number): string {
  const bytes = new Uint8Array(length);
  crypto.getRandomValues(bytes);
  let out = "";
  for (const byte of bytes) out += HEX_ALPHABET[byte % HEX_ALPHABET.length];
  return out;
}

/**
 * Replaces concrete UUIDs and dynamic resource names with low-cardinality
 * templates before exporting `http.route` on third-party OTLP spans so tenant
 * identifiers and secret names never leave the process.
 */
export function templatizeApiRoute(path: string): string {
  const q = path.indexOf("?");
  const clean = q === -1 ? path : path.slice(0, q);
  const parts = clean.split("/");
  return parts
    .map((segment, index) => {
      if (!segment) return segment;
      if (UUID_SEGMENT.test(segment)) return "{id}";
      const prev = parts[index - 1];
      if (prev === "repositories" || parts[index - 2] === "repositories") {
        return "{param}";
      }
      if (prev && PARAMETERIZED_PARENTS.has(prev) && !FIXED_CHILD_SEGMENTS.has(segment)) {
        return "{param}";
      }
      return segment;
    })
    .join("/");
}

/**
 * A fresh W3C `traceparent` for one request, so a slow page can be attributed
 * to the server-side stages that produced it.
 *
 * Always a new ROOT rather than a continuation: the browser holds no span this
 * request is a child of, and inventing a parent id would attach the server's
 * span to something that never existed.
 */
export function newTraceparent(): string {
  return [
    TRACEPARENT_VERSION,
    randomHex(TRACE_ID_HEX_LEN),
    randomHex(SPAN_ID_HEX_LEN),
    TRACEPARENT_SAMPLED,
  ].join("-");
}

/**
 * True for the abort a caller asked for. `fetch` rejects with a DOMException
 * whose `name` is `AbortError`; some runtimes and test doubles surface a plain
 * Error instead, so the name is what is checked rather than the class.
 */
function isAbort(cause: unknown): boolean {
  return cause instanceof Error && cause.name === "AbortError";
}

/** True for the abort `AbortSignal.timeout` raises — `TimeoutError`, never `AbortError`. */
function isTimeout(cause: unknown): boolean {
  return cause instanceof Error && cause.name === "TimeoutError";
}

/** A cancel or a timeout: the two ways a request ends without an answer. */
export function isTransportInterrupt(cause: unknown): boolean {
  return isAbort(cause) || isTimeout(cause);
}

/**
 * Maps a fetch or body-read rejection to the transport's error classes. A
 * navigation abort is not a failure: rethrowing the raw DOMException leaves
 * every caller to recognise it, and the ones that do not turn a page the user
 * already left into an unhandled rejection. A timeout IS a failure: the
 * timeout the caller asked for through its own signal.
 * Anything else is returned as it came, for the caller to throw.
 */
export function classifyTransportFailure(cause: unknown, path: string): unknown {
  if (isAbort(cause)) return new RequestCancelledError(path);
  if (isTimeout(cause)) {
    return new ApiError(`request to ${path} timed out`, HTTP_STATUS_REQUEST_TIMEOUT, RETRY_CODE_TIMEOUT);
  }
  return cause;
}

// The RFC 7807 problem+json shape every error body carries — see
// rustd/crates/daemon/afd_http/src/envelope.rs, ProblemResponse.
type ProblemBody = {
  detail?: string;
  title?: string;
  error_code?: string;
  request_id?: string;
  user_message?: string;
  etag?: string;
};

// The signal that bounds the fetch bounds the body stream too, so a cancel or
// a timeout can land here as easily as before the headers arrived — and must
// mean the same thing, never a success body typed as `T`. A body that is not
// JSON (an intermediary's HTML 502 page) still needs a status to report, so
// that case keeps the status text as its detail. A stream that broke before
// the body ended is neither: it is the socket failure it was.
async function readBody(res: Response, path: string): Promise<unknown> {
  try {
    return await res.json();
  } catch (cause) {
    if (isTransportInterrupt(cause)) throw classifyTransportFailure(cause, path);
    if (cause instanceof SyntaxError) return { detail: res.statusText };
    throw cause;
  }
}

export function parseRetryAfterHeaderValue(headerVal: string | null): number | null {
  if (!headerVal) return null;
  const n = Number(headerVal);
  if (Number.isFinite(n) && n >= 0) return n * MS_PER_SECOND;
  return null;
}

// Reads Retry-After off a response. Typed to need only an optional `Headers`
// so it tolerates header-less duck-typed responses (test doubles, exotic
// runtimes); a missing Headers reads as "no Retry-After" rather than throwing.
function retryAfterFrom(res: { headers?: Headers }): number | null {
  return res.headers ? parseRetryAfterHeaderValue(res.headers.get("retry-after")) : null;
}

// Reads the ETag off a response. Typed with optional `headers` for the same
// reason as `retryAfterFrom` — header-less duck-typed responses (test doubles)
// read as "no ETag" rather than throwing.
function etagFrom(res: { headers?: Headers }): string | null {
  return res.headers ? res.headers.get("etag") : null;
}

export async function request<T>(
  path: string,
  init: RequestInit,
  token: string,
): Promise<T> {
  return (await requestWithEtag<T>(path, init, token)).data;
}

// Like `request`, but also surfaces the `ETag` response header. Used by the
// optimistic-concurrency surfaces (the fleet console's source editor, the
// catalog row editor): the caller holds the tag and sends it back as `If-Match`
// on the next write, so a concurrent edit is a 412 rather than a silent
// overwrite. `etag` is null when the endpoint sets no header.
export async function requestWithEtag<T>(
  path: string,
  init: RequestInit,
  token: string,
): Promise<{ data: T; etag: string | null }> {
  if (methodOf(init) === HTTP_METHOD.GET) recordWorkspaceFetchForAcceptance(path);
  const res = await sendRequest(path, init, token);
  return readResponse<T>(res, path);
}

function methodOf(init: RequestInit): string {
  return (init.method ?? HTTP_METHOD.GET).toUpperCase();
}

function explicitTraceparentOf(headers: HeadersInit | undefined): string | undefined {
  return headers ? new Headers(headers).get(HEADER_TRACEPARENT) ?? undefined : undefined;
}

function callerHeaderEntries(headers: HeadersInit | undefined): Array<[string, string]> {
  if (!headers) return [];
  if (headers instanceof Headers) return Array.from(headers.entries());
  if (Array.isArray(headers)) return headers;
  return Object.entries(headers);
}

function buildRequestHeaders(
  callerHeaders: HeadersInit | undefined,
  token: string,
  traceparent: string,
): Record<string, string> {
  const out: Record<string, string> = {};
  let hasContentType = false;
  for (const [key, value] of callerHeaderEntries(callerHeaders)) {
    const lower = key.toLowerCase();
    if (lower === "authorization" || lower === HEADER_TRACEPARENT) continue;
    if (lower === "content-type") hasContentType = true;
    out[key] = value;
  }
  if (!hasContentType) out["Content-Type"] = "application/json";
  out.Authorization = `Bearer ${token}`;
  out[HEADER_TRACEPARENT] = traceparent;
  return out;
}

// The send: the fetch and the abort classification. Server-side requests run
// inside an `agentsfleet-app` OTLP span sharing `traceparent` with `agentsfleetd`.
async function sendRequest(path: string, init: RequestInit, token: string): Promise<Response> {
  const perform = async (traceparent: string): Promise<Response> => {
    try {
      return await fetch(`${BASE}${path}`, {
        ...init,
        headers: buildRequestHeaders(init.headers, token, traceparent),
      });
    } catch (cause) {
      throw classifyTransportFailure(cause, path);
    }
  };
  if (typeof window !== "undefined") return perform(explicitTraceparentOf(init.headers) ?? newTraceparent());
  const parentTraceparent = explicitTraceparentOf(init.headers);
  return withServerSpan(
    "afd.http.request",
    { "http.request.method": methodOf(init), "http.route": templatizeApiRoute(path) },
    async (traceparent, recordAttr) => {
      const response = await perform(traceparent);
      recordAttr("http.response.status_code", response.status);
      return response;
    },
    parentTraceparent,
  );
}

// The read: the status, the ETag, and the RFC 7807 parse.
async function readResponse<T>(res: Response, path: string): Promise<{ data: T; etag: string | null }> {
  const etag = etagFrom(res);

  if (res.status === 204) return { data: undefined as T, etag };

  const body = await readBody(res, path);

  if (!res.ok) {
    // `user_message` (when present) is the curated dashboard-safe sentence for
    // this code — preferred over `detail`/`title`, which are written for the
    // CLI/API audience and often carry internal nouns a dashboard user can't
    // act on.
    const problem = body as ProblemBody;
    const retryAfterMs = retryAfterFrom(res);
    throw new ApiError(
      problem.user_message ?? problem.detail ?? problem.title ?? res.statusText,
      res.status,
      problem.error_code ?? "UZ-UNKNOWN",
      problem.request_id,
      retryAfterMs,
      // A 412 carries the resource's current etag in the body so the editor can
      // rebase without a second GET (REST guide §4).
      problem.etag ?? etag,
    );
  }

  return { data: body as T, etag };
}
