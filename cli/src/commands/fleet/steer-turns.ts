import { replyPrinter, textPrinter } from "./reply-text.ts";
import { ActivityPrinter } from "./task-activity.ts";
import { LifecycleActivityPrinter } from "./lifecycle-activity.ts";
import { ToolActivityPrinter } from "./tool-activity.ts";
import { createTurnFrameHandler, readContinuedByTurnId, type TurnPresentation, type TurnReplySink } from "./turn-stream-handler.ts";
import { setTimeout as delay } from "node:timers/promises";
import { Effect, Redacted, Schema } from "effect";
import { CLI_ERROR_TAG, ServerError, type CliError } from "../../errors/index.ts";
import { SUGGESTION_INSPECT_TURNS } from "./steer-prompt.ts";
import { TURN_STATUS, isTerminalTurnStatus } from "../../constants/turn-status.ts";
import { authHeaders } from "../../lib/http.ts";
import {
  streamGet as defaultStreamGet,
  type SseFrame,
  type StreamGetCallback,
} from "../../lib/sse.ts";
import { CliConfig } from "../../services/config.ts";
import { HttpClient } from "../../services/http-client.ts";
import { Output } from "../../services/output.ts";
import {
  wsFleetTurnPath,
  wsFleetTurnsStreamPath,
} from "../../lib/api-paths.ts";
import { isRecord } from "../../lib/guards.ts";

export const FALLBACK_POLL_MS = 1_500;
export const FALLBACK_POLL_BACKOFF_CAP_MS = 10_000;
const TURN_NOT_FOUND_CODE = "UZ-AGT-015";
export const STATUS_COMPLETE = "complete" as const;
export const STATUS_SSE_DISCONNECTED = "sse_disconnected" as const;
export const STATUS_SSE_ERROR = "sse_error" as const;
export const STATUS_TIMEOUT = "timeout" as const;

// Frame kinds mirror the daemon's activity_publisher KIND_* constants — the
// wire values these frames arrive with.
export const KIND_CHUNK = "chunk" as const;
export const KIND_TURN_COMPLETE = "turn_complete" as const;

// Longest the POST will wait for the tail's subscription to be live, long
// enough for a slow link to connect. A tail that can't open inside this window
// degrades to post-then-poll; the send is never blocked on a broken stream.
// limit: CL01
export const TAIL_OPEN_MAX_WAIT_MS = 10_000;
// Three missed 15 s server heartbeats hand a silent tail back to durable polling.
// limit: CL02
const TAIL_SILENCE_TIMEOUT_MS = 45_000;
// not a limit: JavaScript 32-bit signed timer upper bound; larger delays overflow to 1 ms
const MAX_TIMEOUT_MS = 2_147_483_647;

export type SteerOutcome =
  | {
      readonly kind: typeof STATUS_COMPLETE;
      readonly status: string;
      readonly turnId?: string;
      readonly savedTurn?: Record<string, unknown>;
    }
  | { readonly kind: typeof STATUS_TIMEOUT }
  | { readonly kind: typeof STATUS_SSE_DISCONNECTED }
  | { readonly kind: typeof STATUS_SSE_ERROR; readonly detail: string };
export type PolledSteerOutcome =
  | Extract<SteerOutcome, { readonly kind: typeof STATUS_COMPLETE }>
  | Extract<SteerOutcome, { readonly kind: typeof STATUS_TIMEOUT }>;

type StreamGetFn = typeof defaultStreamGet;
type PollSleepFn = (ms: number, signal: AbortSignal) => Promise<void>;

// How the pre-send wait ended. A timed-out tail is untrusted for the turn:
// it may have missed the opening frames, so rendering from it could present
// a truncated reply as complete — the caller closes it and polls instead.
export const TAIL_OPENED = "tail_opened" as const;
export const TAIL_SETTLED = "tail_settled" as const;
export const TAIL_TIMED_OUT = "tail_timed_out" as const;
export type TailReadiness =
  | typeof TAIL_OPENED
  | typeof TAIL_SETTLED
  | typeof TAIL_TIMED_OUT;

export interface TurnTailHandle {
  readonly presentation: TurnPresentation;
  readonly restoreReply: TurnReplySink["complete"];
  readonly awaitReady: () => Promise<TailReadiness>;
  readonly awaitOutcome: () => Promise<SteerOutcome>;
  readonly deliverTurnId: (id: string) => void;
  readonly close: () => Promise<void>;
}

interface PreIdBuffer {
  readonly cb: StreamGetCallback;
  readonly promote: (filtered: StreamGetCallback) => boolean;
}

// Buffers every frame until the turn id is known, then hands the stream to a
// filtered callback: buffered frames replay through it in arrival order, and
// `promote` returns false when a replayed frame asks the stream to stop.
// Nothing is dropped: the buffer lives for one POST round-trip, the time
// until the 202 names the turn, so a frame count or byte cap would only cut
// the opening of a reply.
const makePreIdBuffer = (signal: AbortSignal): PreIdBuffer => {
  const entries: SseFrame[] = [];
  let live: StreamGetCallback | null = null;
  const cb: StreamGetCallback = (event) => {
    if (signal.aborted) return false;
    if (live) return live(event);
    entries.push(event);
    return undefined;
  };
  const promote = (filtered: StreamGetCallback): boolean => {
    live = filtered;
    for (const frame of entries.splice(0)) {
      if (filtered(frame) === false) return false;
    }
    return true;
  };
  return Object.freeze({ cb, promote });
};

// Ready = headers accepted (subscription live) OR the stream settled (a
// broken tail must not block the send) OR the bounded wait elapsed. The
// losing timer is always cleared; the caller branches on which one won.
const boundedReady = (
  opened: Promise<void>,
  finished: Promise<unknown>,
  maxWaitMs: number = TAIL_OPEN_MAX_WAIT_MS,
): (() => Promise<TailReadiness>) => () => {
  let timer: ReturnType<typeof setTimeout> | null = null;
  const waitMs = validDurationMs(maxWaitMs, TAIL_OPEN_MAX_WAIT_MS);
  const bounded = new Promise<TailReadiness>((resolve) => {
    timer = setTimeout(() => resolve(TAIL_TIMED_OUT), waitMs);
  });
  return Promise.race([
    opened.then((): TailReadiness => TAIL_OPENED),
    finished.then((): TailReadiness => TAIL_SETTLED),
    bounded,
  ]).finally(() => {
    if (timer) clearTimeout(timer);
  });
};

// Opens the live tail BEFORE the message posts, so no frame of the steered
// turn can be published before a subscriber exists (the activity channel has
// no replay). `awaitOutcome` is a thunk: it reads the outcome only after the
// stream settles AND any pending replay ran, so a stream that ended pre-id
// still reports a buffered turn_complete instead of a stale disconnect.
export const openTurnTail = (
  wsId: string,
  fleetId: string,
  token: Redacted.Redacted<string>,
  streamGet: StreamGetFn,
  signal?: AbortSignal,
  tailOpenMaxWaitMs: number = TAIL_OPEN_MAX_WAIT_MS,
): Effect.Effect<TurnTailHandle, never, CliConfig | Output> =>
  Effect.gen(function* () {
    const config = yield* CliConfig;
    const output = yield* Output;
    const url = `${config.apiUrl.replace(/\/$/, "")}${wsFleetTurnsStreamPath(wsId, fleetId)}`;
    const headers = authHeaders({ token: Redacted.value(token) });
    const { reply, printLine, presentation } = makeTurnPresentation(output);
    let outcome: SteerOutcome = { kind: STATUS_SSE_DISCONNECTED };
    const ctrl = new AbortController();
    const streamSignal = signal ? AbortSignal.any([signal, ctrl.signal]) : ctrl.signal;
    const buffer = makePreIdBuffer(streamSignal);
    const { promise: opened, resolve: markOpened } = Promise.withResolvers<void>();
    const finished = streamGet(url, headers, buffer.cb, { signal: streamSignal, onOpen: markOpened, idleTimeoutMs: TAIL_SILENCE_TIMEOUT_MS })
      .then((): SteerOutcome | null => null)
      .catch((err): SteerOutcome => ({ kind: STATUS_SSE_ERROR, detail: err instanceof Error ? err.message : String(err) }));
    const deliverTurnId = (id: string): void => {
      const filtered = createTurnFrameHandler({ printLine, reply, turnId: id, presentation }, (done) => {
        outcome = { kind: STATUS_COMPLETE, status: done.status, turnId: done.turnId };
      });
      if (!buffer.promote(filtered)) ctrl.abort();
    };
    return Object.freeze({
      presentation,
      restoreReply: reply.complete,
      awaitReady: boundedReady(opened, finished, tailOpenMaxWaitMs),
      // A buffered turn_complete wins over a late stream error — the answer
      // is already known, so no redundant poll.
      awaitOutcome: (): Promise<SteerOutcome> =>
        finished.then((sseError) => {
          reply.flush();
          return outcome.kind === STATUS_COMPLETE ? outcome : sseError ?? outcome;
        }),
      deliverTurnId,
      // Joins the stream's settlement so a failed turn never returns while
      // its client-side teardown is still in flight.
      close: (): Promise<void> => { ctrl.abort(); return finished.then(reply.flush); },
    });
  });

// Validate the fields we consume, keeping the original row for later tool reads.
const isSavedTurn = Schema.is(Schema.Struct({
  turn_id: Schema.String,
  status: Schema.Literals(Object.values(TURN_STATUS)),
  response_text: Schema.optional(Schema.NullOr(Schema.String)),
}));
const PENDING_READ = Symbol("turn pending");

const notYetSaved = (error: CliError): boolean =>
  error._tag === CLI_ERROR_TAG.server && error.status === 404 && error.code === TURN_NOT_FOUND_CODE;

const isTransientPollError = (error: CliError): boolean =>
  (error._tag === CLI_ERROR_TAG.network || error._tag === CLI_ERROR_TAG.server) &&
  error.transient;

const defaultPresentation = (output: Output, printLine: (line: string) => void): TurnPresentation => ({
  activity: new ActivityPrinter(printLine),
  tools: new ToolActivityPrinter(printLine, output.screen?.style),
  lifecycle: new LifecycleActivityPrinter(printLine),
});

export const pollTurnTerminal = (
  wsId: string, fleetId: string, turnId: string, token: Redacted.Redacted<string>,
  signal?: AbortSignal, presentation?: TurnPresentation,
  pollIntervalMs: number = FALLBACK_POLL_MS, sleepFn: PollSleepFn = defaultPollSleep,
): Effect.Effect<PolledSteerOutcome, CliError, HttpClient | Output> =>
  Effect.gen(function* () {
    const http = yield* HttpClient;
    const output = yield* Output;
    const printLine = textPrinter(output);
    const shown = presentation ?? defaultPresentation(output, printLine);
    printLine("Reading saved activity after the live stream ended.");
    let activeTurnId = turnId;
    const seen = new Set<string>([turnId]);
    let observed = false;
    let malformed = false;
    const pollBackoffCapMs = Math.max(pollIntervalMs, FALLBACK_POLL_BACKOFF_CAP_MS);
    let pollDelayMs = pollIntervalMs;
    while (!signal?.aborted) { // oxlint-disable-line no-unmodified-loop-condition -- external AbortSignal terminates it
      const res = yield* readPollTurn(http, wsFleetTurnPath(wsId, fleetId, activeTurnId), token, observed, signal);
      let progressed = false;
      if (isRecord(res) && isSavedTurn(res) && res.turn_id === activeTurnId) {
        observed = true;
        malformed = false;
        progressed = shown.activity.history(res["durable_task_activity"]);
        if (isTerminalTurnStatus(res.status)) {
          shown.tools.history(res["tool_calls"]);
          const next = res.status === TURN_STATUS.WAITING ? readContinuedByTurnId(res) : undefined;
          if (next && !seen.has(next)) {
            if (res["effort_fallback"]) replyPrinter(output, printLine).complete(undefined, res["effort_fallback"]);
            seen.add(next);
            activeTurnId = next;
            observed = false;
            pollDelayMs = pollIntervalMs;
            continue;
          }
          replyPrinter(output, printLine).complete(res.response_text, res["effort_fallback"]);
          return { kind: STATUS_COMPLETE, status: res.status, turnId: activeTurnId, savedTurn: res } as const;
        }
      } else if (res !== PENDING_READ) {
        // Tolerate one incomplete read, but don't poll a malformed 200 forever.
        if (malformed) return yield* Effect.fail(malformedTurnError());
        malformed = true;
      }
      if (signal?.aborted) break;
      if (progressed) pollDelayMs = pollIntervalMs;
      const waitMs = validDurationMs(pollDelayMs, FALLBACK_POLL_MS);
      pollDelayMs = Math.min(pollDelayMs * 2, pollBackoffCapMs);
      yield* sleepForPoll(sleepFn, waitMs, signal);
    }
    return { kind: STATUS_TIMEOUT } as PolledSteerOutcome;
  });

const defaultPollSleep: PollSleepFn = (ms, signal) => delay(ms, undefined, { signal });

const readPollTurn = (
  http: HttpClient,
  path: string,
  token: Redacted.Redacted<string>,
  observed: boolean,
  signal?: AbortSignal,
): Effect.Effect<unknown, CliError> =>
  http.request<unknown>({ path, token, signal }).pipe(
    Effect.catch((error) =>
      signal?.aborted || (!observed && notYetSaved(error)) || isTransientPollError(error)
        ? Effect.succeed(PENDING_READ)
        : Effect.fail(error),
    ),
  );

const malformedTurnError = (): ServerError => new ServerError({
  code: "BAD_RESPONSE", status: 502, requestId: null,
  detail: "Could not read the saved turn", suggestion: SUGGESTION_INSPECT_TURNS,
});

const sleepForPoll = (sleepFn: PollSleepFn, ms: number, signal?: AbortSignal): Effect.Effect<void> =>
  Effect.tryPromise((owner) =>
    sleepFn(ms, signal ? AbortSignal.any([signal, owner]) : owner),
  ).pipe(Effect.ignore);

const validDurationMs = (value: number, fallback: number): number =>
  Number.isFinite(value) && value >= 1 && value <= MAX_TIMEOUT_MS ? value : fallback;

const makeTurnPresentation = (output: Output) => {
  const printText = textPrinter(output);
  const reply = replyPrinter(output, printText);
  const printLine = (line: string): void => { reply.breakForActivity(); printText(line); };
  return {
    reply,
    printLine,
    presentation: {
      activity: new ActivityPrinter(printLine),
      tools: new ToolActivityPrinter(printLine, output.screen?.style),
      lifecycle: new LifecycleActivityPrinter(printLine),
    },
  };
};
