import { ActivityPrinter, activityText } from "./task-activity.ts";
import { AttemptOutput } from "./attempt-output.ts";
import { LifecycleActivityPrinter } from "./lifecycle-activity.ts";
import { ToolActivityPrinter } from "./tool-activity.ts";
import { setTimeout as delay } from "node:timers/promises";
import { Effect, Redacted } from "effect";
import { CLI_ERROR_TAG, type CliError } from "../../errors/index.ts";
import { TURN_STATUS } from "../../constants/turn-status.ts";
import { authHeaders } from "../../lib/http.ts";
import {
  streamGet as defaultStreamGet,
  type SseFrame,
  type StreamGetCallback,
} from "../../lib/sse.ts";
import { ui } from "../../output/index.ts";
import { CliConfig } from "../../services/config.ts";
import { HttpClient } from "../../services/http-client.ts";
import { Output, OUTPUT_FORMAT } from "../../services/output.ts";
import {
  wsFleetTurnPath,
  wsFleetTurnsStreamPath,
} from "../../lib/api-paths.ts";
import { isString, isRecord } from "../../lib/guards.ts";

const FALLBACK_POLL_MS = 1_500;
const TURN_NOT_FOUND_CODE = "UZ-AGT-015";
export const STATUS_COMPLETE = "complete" as const;
export const STATUS_SSE_DISCONNECTED = "sse_disconnected" as const;
export const STATUS_SSE_ERROR = "sse_error" as const;
const FIELD_STATUS = "status" as const;
const FIELD_TEXT = "text" as const;
export const STATUS_TIMEOUT = "timeout" as const;

// Frame kinds mirror the daemon's activity_publisher KIND_* constants — the
// wire values these frames arrive with.
export const KIND_CHUNK = "chunk" as const;
export const KIND_TURN_COMPLETE = "turn_complete" as const;

// Longest the POST will wait for the tail's subscription to be live. A tail
// that can't open inside this window degrades to post-then-poll; the send is
// never blocked on a broken stream.
export const TAIL_OPEN_MAX_WAIT_MS = 2_000;

export type SteerOutcome =
  | { readonly kind: typeof STATUS_COMPLETE; readonly status: string; readonly savedTurn?: Record<string, unknown> }
  | { readonly kind: typeof STATUS_TIMEOUT }
  | { readonly kind: typeof STATUS_SSE_DISCONNECTED }
  | { readonly kind: typeof STATUS_SSE_ERROR; readonly detail: string };
export type PolledSteerOutcome =
  | Extract<SteerOutcome, { readonly kind: typeof STATUS_COMPLETE }>
  | Extract<SteerOutcome, { readonly kind: typeof STATUS_TIMEOUT }>;

type StreamGetFn = typeof defaultStreamGet;

const isTerminal = (status: string): boolean =>
  status === TURN_STATUS.PROCESSED ||
  status === TURN_STATUS.FLEET_ERROR ||
  status === TURN_STATUS.GATE_BLOCKED ||
  status === TURN_STATUS.WAITING ||
  status === TURN_STATUS.SLEEPING ||
  status === TURN_STATUS.CANCELLED;

interface SteerFrameHandlers {
  readonly printLine: (line: string) => void;
  readonly reply: ReturnType<typeof replyPrinter>;
  readonly turnId: string;
  readonly presentation: SteerPresentation;
}

interface SteerPresentation {
  readonly activity: ActivityPrinter;
  readonly tools: ToolActivityPrinter;
  readonly lifecycle: LifecycleActivityPrinter;
}

const makeFrameCallback = (
  handlers: SteerFrameHandlers,
  setOutcome: (next: SteerOutcome) => void,
): StreamGetCallback => {
  const {activity, tools, lifecycle} = handlers.presentation;
  const {reply} = handlers;
  const attempt = new AttemptOutput(handlers.printLine, () => { activity.reset(); tools.reset(); lifecycle.reset(); reply.reset(); });
  return (event) => {
  const payload = event.data as Record<string, unknown> | null | undefined;
  if (!isRecord(payload)) return undefined;
  // Frames without a turn_id are dropped too: the daemon stamps every
  // activity frame (activity_publisher), so an id-less frame's ownership is
  // unknown and rendering it would break the one-turn-only invariant.
  const frameTurnId = payload["turn_id"];
  if (frameTurnId !== handlers.turnId || !attempt.accept(event.type, payload)) return undefined;
  if (activity.frame(event.type, payload)) return undefined;
  if (lifecycle.frame(event.type, payload)) return undefined;
  if (tools.frame(event.type, payload)) return undefined;
  if (event.type === KIND_CHUNK && payload["text_kind"] === "reasoning") return undefined;
  if (event.type === KIND_CHUNK && isString(payload[FIELD_TEXT])) {
    reply.chunk(payload[FIELD_TEXT]);
    return undefined;
  }
  if (event.type === KIND_TURN_COMPLETE) {
    reply.complete(payload["final_reply"]);
    const status = isString(payload[FIELD_STATUS]) ? payload[FIELD_STATUS] : "unknown";
    setOutcome({ kind: STATUS_COMPLETE, status });
    return false;
  }
  return undefined;
  };
};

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
  readonly presentation: SteerPresentation;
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
const makePreIdBuffer = (): PreIdBuffer => {
  const entries: SseFrame[] = [];
  let live: StreamGetCallback | null = null;
  const cb: StreamGetCallback = (event) => {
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
): (() => Promise<TailReadiness>) => () => {
  let timer: ReturnType<typeof setTimeout> | null = null;
  const bounded = new Promise<TailReadiness>((resolve) => {
    timer = setTimeout(() => resolve(TAIL_TIMED_OUT), TAIL_OPEN_MAX_WAIT_MS);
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
): Effect.Effect<TurnTailHandle, never, CliConfig | Output> =>
  Effect.gen(function* () {
    const config = yield* CliConfig;
    const output = yield* Output;
    const url = `${config.apiUrl.replace(/\/$/, "")}${wsFleetTurnsStreamPath(wsId, fleetId)}`;
    const headers = authHeaders({ token: Redacted.value(token) });
    const reply = replyPrinter(output);
    const printText = textPrinter(output);
    const printLine = (line: string): void => { reply.breakForActivity(); printText(line); };
    const presentation = {
      activity: new ActivityPrinter(printLine),
      tools: new ToolActivityPrinter(printLine, output.screen?.style),
      lifecycle: new LifecycleActivityPrinter(printLine),
    };
    let outcome: SteerOutcome = { kind: STATUS_SSE_DISCONNECTED };
    const ctrl = new AbortController();
    const streamSignal = signal ? AbortSignal.any([signal, ctrl.signal]) : ctrl.signal;
    const buffer = makePreIdBuffer();
    const { promise: opened, resolve: markOpened } = Promise.withResolvers<void>();
    const finished = streamGet(url, headers, buffer.cb, { signal: streamSignal, onOpen: markOpened })
      .then((): SteerOutcome | null => null)
      .catch(
        (err): SteerOutcome => ({
          kind: STATUS_SSE_ERROR,
          detail: err instanceof Error ? err.message : String(err),
        }),
      );
    const deliverTurnId = (id: string): void => {
      const filtered = makeFrameCallback({ printLine, reply, turnId: id, presentation }, (next) => {
        outcome = next;
      });
      if (!buffer.promote(filtered)) ctrl.abort();
    };
    return Object.freeze({
      presentation,
      awaitReady: boundedReady(opened, finished),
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
      close: (): Promise<void> => {
        ctrl.abort();
        return finished.then(reply.flush);
      },
    });
  });

// A saved turn's outcome once it has settled, after printing what it did; a
// turn still running answers undefined.
const settledOutcome = (
  res: unknown,
  turnId: string,
  presentation: SteerPresentation,
  printLine: (line: string) => void,
): PolledSteerOutcome | undefined => {
  if (!isRecord(res) || res.turn_id !== turnId) return undefined;
  presentation.activity.history(res["durable_task_activity"]);
  if (!isString(res.status) || !isTerminal(res.status)) return undefined;
  presentation.tools.history(res["tool_calls"]);
  if (isString(res["response_text"]) && res["response_text"]) printLine(`Final reply:\n${activityText(res["response_text"])}`);
  return { kind: STATUS_COMPLETE, status: res.status, savedTurn: res };
};

const textPrinter = (output: Output) => (line: string): void => {
  if (output.format === OUTPUT_FORMAT.text) Effect.runSync(output.info(line));
};

/** Answer chunks split words arbitrarily. Keep them together until activity or settlement. */
function replyPrinter(output: Output) {
  const printLine = textPrinter(output);
  const write = output.format === OUTPUT_FORMAT.text ? output.write : undefined;
  let streamed = "";
  let open = false;
  let interleaved = false;
  const flush = () => {
    if (open && !streamed.endsWith("\n") && write) Effect.runSync(write("\n"));
    open = false;
  };
  return {
    chunk(raw: string) {
      const text = activityText(raw);
      if (!text) return;
      if (!write) { printLine(`${ui.dim("[claw]")} ${text}`); return; }
      if (!open) printLine(streamed ? "Reply continued" : "Final reply:");
      Effect.runSync(write(text));
      streamed += text;
      open = true;
    },
    complete(raw: unknown) {
      flush();
      if (!isString(raw) || !raw) return;
      const final = activityText(raw);
      if (interleaved || final.trim() !== streamed.trim()) printLine(`Final reply:\n${final}`);
    },
    breakForActivity() {
      interleaved ||= open;
      flush();
    },
    reset() {
      flush();
      streamed = "";
      interleaved = false;
    },
    flush,
  };
}

const notYetSaved = (error: CliError): boolean =>
  error._tag === CLI_ERROR_TAG.server && error.status === 404 && error.code === TURN_NOT_FOUND_CODE;

export const pollTurnTerminal = (
  wsId: string,
  fleetId: string,
  turnId: string,
  token: Redacted.Redacted<string>,
  signal?: AbortSignal,
  presentation?: SteerPresentation,
): Effect.Effect<PolledSteerOutcome, CliError, HttpClient | Output> =>
  Effect.gen(function* () {
    const http = yield* HttpClient;
    const output = yield* Output;
    const printLine = textPrinter(output);
    const shown = presentation ?? {
      activity: new ActivityPrinter(printLine),
      tools: new ToolActivityPrinter(printLine, output.screen?.style),
      lifecycle: new LifecycleActivityPrinter(printLine),
    };
    printLine("Reading saved activity after the live stream ended.");
    // Turn IDs are opaque. The owned detail read avoids inferring a clock
    // from an ID or losing this turn behind a busy fleet's newest page.
    const path = wsFleetTurnPath(wsId, fleetId, turnId);
    // Waits as long as the turn runs: it ends at a terminal status, a failed
    // read, or the caller's signal.
    let observed = false;
    while (!signal?.aborted) { // oxlint-disable-line no-unmodified-loop-condition -- the external AbortSignal terminates it
      const res = yield* http.request<unknown>({ path, token, signal }).pipe(
        // The send can return before the exact turn reaches the read store.
        Effect.catch((error) => signal?.aborted || (!observed && notYetSaved(error))
          ? Effect.succeed(null) : Effect.fail(error)),
      );
      const settled = settledOutcome(res, turnId, shown, printLine);
      if (settled) return settled;
      if (isRecord(res) && res.turn_id === turnId) observed = true;
      if (signal?.aborted) break;
      yield* Effect.tryPromise((owner) =>
        delay(FALLBACK_POLL_MS, undefined, { signal: signal ? AbortSignal.any([signal, owner]) : owner }),
      ).pipe(Effect.ignore);
    }
    return { kind: STATUS_TIMEOUT } as PolledSteerOutcome;
  });
