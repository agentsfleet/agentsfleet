
import { isRecord, isString } from "./guards.ts";

const APIERROR = "ApiError" as const;

// HTTP transport: fetch wrapper, JSON envelope unwrap, and a bounded request
// timeout (default 30s, overridable per call or via AGENTSFLEET_HTTP_TIMEOUT_MS).
// Every non-OK response surfaces as ApiError; the caller never sees a raw
// Response. A request is sent once.
export const DEFAULT_HTTP_TIMEOUT_MS = 30_000;

export interface ApiErrorDetails {
  status?: number;
  code?: string;
  requestId?: string | null;
  body?: unknown;
}

export interface ProblemDetails {
  readonly code?: string | undefined;
  /** What this refusal alone could say, such as the field and its rule. */
  readonly detail?: string | undefined;
  readonly message?: string | undefined;
  /**
   * The daemon's own operator-facing sentence (`user_message`), written for a
   * person rather than a log. `message` stays the machine-terse `detail`, so
   * lower layers keep the wording they match on and only the rendered CliError
   * prefers this one.
   */
  readonly userMessage?: string | undefined;
  readonly requestId?: string | undefined;
}

export class ApiError extends Error {
  override readonly name: typeof APIERROR;
  readonly status: number | undefined;
  readonly code: string | undefined;
  readonly requestId: string | null | undefined;
  readonly body: unknown;

  constructor(message: string, details: ApiErrorDetails = {}) {
    super(message);
    this.name = APIERROR;
    this.status = details.status;
    this.code = details.code;
    this.requestId = details.requestId;
    this.body = details.body;
  }
}

export type FetchImpl = (url: string, init?: RequestInit) => Promise<Response>;

export interface ApiRequestOptions {
  method?: string;
  headers?: Record<string, string>;
  body?: string | FormData;
  timeoutMs?: number;
  fetchImpl?: FetchImpl | undefined;
  signal?: AbortSignal | undefined;
}

export async function apiRequest(url: string, options: ApiRequestOptions = {}): Promise<unknown> {
  options.signal?.throwIfAborted();
  const timeoutMs = options.timeoutMs ?? DEFAULT_HTTP_TIMEOUT_MS;
  const fetchImpl: FetchImpl | undefined = options.fetchImpl ?? (globalThis.fetch as FetchImpl | undefined);
  if (typeof fetchImpl !== "function") {
    throw new ApiError("fetch is unavailable", { code: "NO_FETCH" });
  }

  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), timeoutMs);

  try {
    const init: RequestInit = {
      method: options.method ?? "GET",
      headers: options.headers ?? {},
      signal: options.signal ? AbortSignal.any([options.signal, ctrl.signal]) : ctrl.signal,
    };
    if (options.body !== undefined) init.body = options.body;
    const res = await fetchImpl(url, init);

    const text = await res.text();
    options.signal?.throwIfAborted();
    let json: unknown = null;
    if (text.length > 0) {
      try {
        json = JSON.parse(text);
      } catch {
        json = null;
      }
    }

    if (!res.ok) {
      const problem = readProblemDetails(json);
      const errorCode = problem.code ?? `HTTP_${res.status}`;
      const requestId = problem.requestId ?? null;
      const message = problem.message ?? res.statusText ?? "request failed";
      throw new ApiError(message, {
        status: res.status,
        code: errorCode,
        requestId,
        body: json ?? text,
      });
    }

    return json ?? {};
  } catch (err) {
    if (options.signal?.aborted) throw options.signal.reason;
    if (isRecord(err) && (err as { name?: unknown }).name === "AbortError") {
      throw new ApiError(`request timed out after ${timeoutMs}ms`, {
        status: 408,
        code: "TIMEOUT",
      });
    }
    throw err;
  } finally {
    clearTimeout(timer);
  }
}

const readString = (value: unknown): string | undefined =>
  isString(value) ? value : undefined;

export function readProblemDetails(value: unknown): ProblemDetails {
  if (!isRecord(value)) return {};
  const body = value as Record<string, unknown>;
  const detail = readString(body.detail);
  return {
    code: readString(body.error_code),
    detail,
    message: detail ?? readString(body.title),
    userMessage: readString(body.user_message),
    requestId: readString(body.request_id),
  };
}

export interface AuthCredentials {
  token?: string | null | undefined;
}

export function authHeaders(auth?: AuthCredentials | null): Record<string, string> {
  const headers: Record<string, string> = {
    "Content-Type": "application/json",
  };

  if (auth?.token) {
    headers.Authorization = `Bearer ${auth.token}`;
  }

  return headers;
}
