// Auto-retry eligibility and backoff helpers for HttpClient.
// GET and operation_id-carrying JSON / multipart requests retry once on
// 429 (UZ-API-001) and transient 502/503/504 responses.

import type { HttpMethod } from "../constants/http-method.ts";
import type { ApiError } from "../lib/http.ts";

import { HTTP_METHOD } from "../constants/http-method.ts";
import { isTransientResponse } from "../lib/http-failure.ts";

const ERR_RATE_LIMITED = "UZ-API-001";
const TRANSIENT_RETRY_STATUSES: ReadonlySet<number> = new Set([502, 503, 504]);
// not a limit: fallback pause matching DM01's 1 s Retry-After when header is omitted
const RATE_LIMIT_FALLBACK_DELAY_MS = 1_000;
// not a limit: short pause before one auto-retry on transient 502/503/504 responses
const TRANSIENT_RETRY_DELAY_MS = 250;

export const canAutoRetry = async (method: HttpMethod, rawBody: unknown): Promise<boolean> =>
  method === HTTP_METHOD.get
    ? true
    : rawBody instanceof FormData
      ? formDataHasOperationId(rawBody)
      : hasNonEmptyOperationId(rawBody);

export const retryDelayMsFor = (err: ApiError): number | null => {
  if (err.status === 429 && err.code === ERR_RATE_LIMITED) {
    return err.retryAfterMs ?? RATE_LIMIT_FALLBACK_DELAY_MS;
  }
  if (
    err.status !== undefined &&
    TRANSIENT_RETRY_STATUSES.has(err.status) &&
    isTransientResponse(err)
  ) {
    return err.retryAfterMs ?? TRANSIENT_RETRY_DELAY_MS;
  }
  return null;
};

export const waitRetryDelay = async (ms: number, signal: AbortSignal): Promise<void> => {
  signal.throwIfAborted();
  if (ms <= 0) return;
  await new Promise<void>((resolve, reject) => {
    const onAbort = (): void => {
      clearTimeout(timer);
      reject(signal.reason);
    };
    const timer = setTimeout(() => {
      signal.removeEventListener("abort", onAbort);
      resolve();
    }, ms);
    signal.addEventListener("abort", onAbort, { once: true });
  });
};

const hasNonEmptyOperationId = (value: unknown): boolean =>
  typeof value === "object" &&
  value !== null &&
  "operation_id" in value &&
  typeof value.operation_id === "string" &&
  value.operation_id.trim().length > 0;

const formDataHasOperationId = async (form: FormData): Promise<boolean> => {
  const part = form.get("request");
  if (part === null) return false;
  const raw = typeof part === "string" ? part : await part.text();
  try {
    return hasNonEmptyOperationId(JSON.parse(raw));
  } catch {
    return false;
  }
};
