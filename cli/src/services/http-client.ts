// HttpClient service — wraps apiRequest from lib/http.ts.
// Returns Effects whose error channel carries NetworkError or
// ServerError (no raw ApiError leaks). Each request is sent once.
//
// Authorization is opt-in per request via the `token` option; the
// Credentials service is responsible for reading the on-disk token
// and passing it here as a Redacted value.

import { Effect, Layer, Option, Redacted, Context, Semaphore } from "effect";
import {
  ApiError,
  apiRequest,
  authHeaders,
  readProblemDetails,
  type FetchImpl,
} from "../lib/http.ts";
import { DROP_CODES, PRE_SEND_CODES, isTransientResponse, socketCode } from "../lib/http-failure.ts";
import { CliConfig } from "./config.ts";
import { OUTPUT_FORMAT, Output } from "./output.ts";
import { NetworkError, ServerError } from "../errors/index.ts";
import { isString } from "../lib/guards.ts";
import { HTTP_METHOD, type HttpMethod } from "../constants/http-method.ts";


export interface HttpRequestInput {
  readonly path: string;
  readonly method?: HttpMethod;
  readonly headers?: Record<string, string>;
  readonly body?: unknown;
  readonly token?: Redacted.Redacted<string> | undefined;
  readonly signal?: AbortSignal | undefined;
}

export interface HttpClientShape {
  readonly request: <T = unknown>(
    input: HttpRequestInput,
  ) => Effect.Effect<T, NetworkError | ServerError>;
}

export type HttpClient = HttpClientShape;
export const HttpClient = Context.Service<HttpClient>(
  "agentsfleet/runtime/HttpClient",
);

// Node's fetch says "fetch failed"; Bun says what happened and puts the code
// on the error. Both mean the connection never carried the request, and the
// operator is owed the same suggestion. A code that is not about the
// connection — an invalid URL, a certificate the client rejected — is not
// this, and keeps its own message: telling someone to check their proxy when
// the real answer is "that certificate is not the one I expected" hides the
// one error worth reading closely.
const reachabilityCode = (cause: TypeError): boolean => {
  const code = socketCode(cause);
  return code !== undefined && (DROP_CODES.has(code) || PRE_SEND_CODES.has(code));
};

const isFetchFailed = (cause: unknown): boolean => {
  if (!(cause instanceof TypeError)) return false;
  return socketCode(cause) === undefined
    ? cause.message.toLowerCase().includes("fetch failed")
    : reachabilityCode(cause);
};

export const ERR_WORKSPACE_NAME_EXISTS = "UZ-WORKSPACE-001" as const;
const ERR_INSUFFICIENT_SCOPE = "UZ-AUTH-022";
const ERR_RATE_LIMITED = "UZ-API-001";
// not a limit: fallback pause matching DM01's 1 s Retry-After when header is omitted
const RATE_LIMIT_FALLBACK_DELAY_MS = 1_000;
const WORKSPACE_NAME_EXISTS_SUGGESTION =
  "run `agentsfleet workspace list`, then `agentsfleet workspace use <workspace_id>`, or choose another name";

const apiErrorSuggestion = (cause: ApiError, status: number): string => {
  if (cause.code === ERR_INSUFFICIENT_SCOPE) {
    return "ask your administrator to grant the required permissions";
  }
  if (cause.code === ERR_WORKSPACE_NAME_EXISTS) {
    return WORKSPACE_NAME_EXISTS_SUGGESTION;
  }
  if (status === 429) {
    return "rate limit reached; wait briefly and retry";
  }
  return status === 401 || status === 403
    ? "re-authenticate with `agentsfleet login`; if you logged into a different server, check the target API URL (--api / AGENTSFLEET_API_URL)"
    : "verify the request payload and retry";
};

// The daemon writes a `user_message` for a person and a `detail` for a log.
// The CLI rendered the log one under the ✕ glyph, so an operator read
// a storage diagnostic where the daemon had already written the sentence
// naming what to fix. Prefer the human one wherever it was sent, except for a
// request the person can correct: its human sentence is the same whatever was
// wrong, and only the `detail` names the field and its rule, which this CLI
// keeps no copy of.
const CORRECTABLE_CODES: ReadonlySet<string | undefined> = new Set(["UZ-REQ-001", "UZ-REQ-002"]);
const renderedDetail = (cause: ApiError): string => {
  const { detail, userMessage } = readProblemDetails(cause.body);
  return (CORRECTABLE_CODES.has(cause.code) ? detail : undefined) ?? userMessage ?? cause.message;
};

// A server that refuses a file can close the connection before it has read all
// of it, so the break may be the answer and not the network.
const uploadBroken = (url: string): NetworkError => new NetworkError({
  detail: "the connection closed while your files were being sent",
  suggestion: "check whether the message arrived before you send it again; a file may be larger than the server takes",
  url,
});

const toCliError = (
  url: string,
  cause: unknown,
  uploading: boolean,
): NetworkError | ServerError => {
  if (cause instanceof ApiError) {
    const status = cause.status ?? 0;
    if (status >= 500 || status === 0) {
      return new ServerError({
        transient: isTransientResponse(cause),
        detail: renderedDetail(cause),
        suggestion:
          "retry; if the error persists, capture the request_id and contact support",
        code: cause.code ?? `HTTP_${status}`,
        status,
        requestId: cause.requestId ?? null,
      });
    }
    return new ServerError({
      transient: isTransientResponse(cause),
      detail: renderedDetail(cause),
      suggestion: apiErrorSuggestion(cause, status),
      code: cause.code ?? `HTTP_${status}`,
      status,
      requestId: cause.requestId ?? null,
    });
  }
  if (isFetchFailed(cause)) {
    if (uploading && cause instanceof TypeError && DROP_CODES.has(socketCode(cause) ?? "")) return uploadBroken(url);
    return new NetworkError({
      transient: true,
      detail: `cannot reach agentsfleet API at ${url}`,
      suggestion:
        "check network connectivity, AGENTSFLEET_API_URL, and any proxy/VPN settings",
      url,
    });
  }
  return new NetworkError({
    detail: cause instanceof Error ? cause.message : String(cause),
    suggestion:
      "retry; if the error persists, capture the output and contact support",
    url,
  });
};

const buildHeaders = (
  base: Record<string, string> | undefined,
  token: Redacted.Redacted<string> | undefined,
  multipart: boolean,
): Record<string, string> => {
  const auth =
    token !== undefined
      ? authHeaders({ token: Redacted.value(token) })
      : { "Content-Type": "application/json" };
  const headers: Record<string, string> = { ...auth, ...(base ?? {}) };
  if (multipart) delete headers["Content-Type"];
  return headers;
};

// A request that is slow or flaky is the thing an operator needs to see, and
// until now there was nothing to see: `--log-level` validated a level and then
// governed no records, because this package emitted none.
//
// The path is reported with its identifiers replaced, so a record names the
// endpoint rather than which fleet someone was looking at. The token never
// appears: it lives in a header this function is not handed.
// The boundary accepts what can FOLLOW an identifier in a request path: the
// next segment, the end of the path, or the query string. Without the last of
// those a path ending in an identifier keeps it whenever a caller appends a
// query — the redaction would hold everywhere except the one shape a reader
// would never think to check.
const ID_SEGMENT = /\/[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}(?=[/?]|$)/g;
const ID_PLACEHOLDER = "/{id}";
// A query VALUE is a row identifier as often as a path segment is, and it does
// not have to look like a UUID to be one: `starting_after` carries an opaque
// cursor, and a memory cursor carries the memory key. Names are what a reader
// needs — which parameters a request sent — so the names stay and the values
// go. A bare flag with no `=` carries no value and is left alone.
const QUERY_SEPARATOR = "?";
const QUERY_PAIR_SEPARATOR = "&";
const QUERY_ASSIGNMENT = "=";
const QUERY_VALUE_PLACEHOLDER = "{value}";
const TRACE_ATTEMPT = "http.attempt";
const STATUS_NONE = "none";
const PROGRESS_DELAY_MS = 400;

/**
 * The endpoint a record names, with every identifier in it replaced.
 *
 * Exported because it is the redaction boundary: a record must name the route
 * somebody called, never the row they were looking at, and that promise is
 * worth asserting directly rather than only through whichever paths today's
 * commands happen to build.
 */
export const endpointOf = (path: string): string => {
  const split = path.indexOf(QUERY_SEPARATOR);
  const route = (split === -1 ? path : path.slice(0, split)).replace(ID_SEGMENT, ID_PLACEHOLDER);
  if (split === -1) return route;
  const named = path
    .slice(split + 1)
    .split(QUERY_PAIR_SEPARATOR)
    .map((pair) => {
      const assigned = pair.indexOf(QUERY_ASSIGNMENT);
      return assigned === -1
        ? pair
        : `${pair.slice(0, assigned)}${QUERY_ASSIGNMENT}${QUERY_VALUE_PLACEHOLDER}`;
    })
    .join(QUERY_PAIR_SEPARATOR);
  return `${route}${QUERY_SEPARATOR}${named}`;
};

const attemptRecord = (method: string, path: string, status: number | undefined, durationMs: number): string =>
  `${TRACE_ATTEMPT} method=${method} endpoint=${endpointOf(path)} ` +
  `status=${status ?? STATUS_NONE} duration_ms=${durationMs}`;

const canAutoRetryRateLimit = (method: HttpMethod, rawBody: unknown): boolean =>
  method === HTTP_METHOD.get ||
  (typeof rawBody === "object" &&
    rawBody !== null &&
    !(rawBody instanceof FormData) &&
    "operation_id" in rawBody &&
    typeof rawBody.operation_id === "string" &&
    rawBody.operation_id.trim().length > 0);

// limit: CH05
const MAX_RETRY_AFTER_MS = 60_000;

const waitRetryDelay = async (ms: number, signal: AbortSignal): Promise<void> => {
  signal.throwIfAborted();
  if (ms <= 0) return;
  await new Promise<void>((resolve, reject) => {
    const onAbort = (): void => { clearTimeout(timer); reject(signal.reason); };
    const timer = setTimeout(() => { signal.removeEventListener("abort", onAbort); resolve(); }, ms);
    signal.addEventListener("abort", onAbort, { once: true });
  });
};

const makeLive = (
  apiUrl: string,
  fetchImpl: FetchImpl | undefined,
  progress?: Effect.Effect<never>,
): HttpClientShape => ({
  request: <T = unknown>(
    input: HttpRequestInput,
  ): Effect.Effect<T, NetworkError | ServerError> => {
    const url = `${apiUrl.replace(/\/$/, "")}${input.path}`;
    const multipart = input.body instanceof FormData;
    const headers = buildHeaders(input.headers, input.token, multipart);
    const body =
      input.body === undefined
        ? undefined
        : multipart || isString(input.body)
          ? input.body
          : JSON.stringify(input.body);
    const method = input.method ?? HTTP_METHOD.get;
    // Collected during the request, emitted after it settles: the hooks are
    // plain callbacks inside a promise, so logging from them would escape the
    // fiber whose level `--log-level` set.
    const trace: string[] = [];
    const request = Effect.tryPromise({
      try: async (signal) => {
        const combinedSignal = input.signal ? AbortSignal.any([input.signal, signal]) : signal;
        for (let attempt = 0; ; attempt += 1) {
          const startedAt = Date.now();
          try {
            const result = await apiRequest(url, {
              method,
              signal: combinedSignal,
              headers,
              ...(body !== undefined ? { body } : {}),
              ...(fetchImpl !== undefined ? { fetchImpl } : {}),
            });
            trace.push(attemptRecord(method, input.path, 200, Date.now() - startedAt));
            return result as T;
          } catch (err) {
            const status = err instanceof ApiError ? err.status : undefined;
            trace.push(attemptRecord(method, input.path, status, Date.now() - startedAt));
            if (
              attempt === 0 &&
              err instanceof ApiError &&
              err.status === 429 &&
              err.code === ERR_RATE_LIMITED &&
              canAutoRetryRateLimit(method, input.body)
            ) {
              const delayMs = err.retryAfterMs ?? RATE_LIMIT_FALLBACK_DELAY_MS;
              if (delayMs <= MAX_RETRY_AFTER_MS) {
                await waitRetryDelay(delayMs, combinedSignal);
                continue;
              }
            }
            throw err;
          }
        }
      },
      catch: (cause) => toCliError(url, cause, multipart),
    });
    // Terminal output belongs to the request scope. A failed draw must not
    // interrupt a write that the server may already have accepted.
    return (progress ? Effect.scoped(
      Effect.forkScoped(Effect.ignoreCause(progress)).pipe(Effect.andThen(request)),
    ) : request).pipe(
      // ensuring, not tap: a request that failed is the one worth reading.
      Effect.ensuring(
        Effect.forEach(trace, (line) => Effect.logDebug(line), { discard: true }),
      ),
    );
  },
});

export const httpClientLayer: Layer.Layer<HttpClient, never, CliConfig> =
  Layer.effect(
    HttpClient,
    Effect.gen(function* () {
      const config = yield* CliConfig;
      return HttpClient.of(makeLive(config.apiUrl, config.fetchImpl));
    }),
  );

export const httpClientWithProgressLayer = Layer.effect(
  HttpClient,
  Effect.gen(function* () {
    const config = yield* CliConfig;
    const output = yield* Output;
    if (output.format !== OUTPUT_FORMAT.text || !output.stdoutIsTty) {
      return HttpClient.of(makeLive(config.apiUrl, config.fetchImpl));
    }
    // Requests can overlap. Only the terminal animation takes a permit.
    const slot = yield* Semaphore.make(1);
    const progress = slot.withPermit(Effect.scoped(
      Effect.sleep(PROGRESS_DELAY_MS).pipe(
        Effect.andThen(output.progress("Waiting for agentsfleet…")),
        Effect.andThen(Effect.never),
      ),
    ));
    return HttpClient.of(
      makeLive(config.apiUrl, config.fetchImpl, progress),
    );
  }),
);

// Token resolution helper for command handlers. Precedence: the env-sourced
// service API key (AGENTSFLEET_API_KEY) wins over the stored login JWT — a
// machine that explicitly exports a key means to act as that principal,
// overriding whatever `agentsfleet login` left on disk.
// Returns the Option-wrapped Redacted value the HttpClient request shape consumes.
export const resolveToken = (
  envToken: Option.Option<Redacted.Redacted<string>>,
  storedToken: Option.Option<Redacted.Redacted<string>>,
): Option.Option<Redacted.Redacted<string>> =>
  Option.isSome(envToken) ? envToken : storedToken;
