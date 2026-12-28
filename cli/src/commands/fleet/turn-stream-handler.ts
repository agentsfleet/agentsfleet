// Event-driven SSE frame handler and lossless waiting-turn reconciliation for
// steered turns and their auto-approved continuation chains. Stays on the same
// open SSE stream via `turn_received` (`actor: "continuation:<id>"`) or
// `turn_complete.continued_by_turn_id`, buffers early child frames until the
// parent settles, degrades on mid-stream `catching_up` gaps (while keeping the
// daemon's opening `hello` + `catching_up(0)` handshake alive), and guards
// cycles with `seenTurns`.

import type { CliError } from "../../errors/index.ts";
import type { SseFrame, StreamGetCallback } from "../../lib/sse.ts";
import type { LifecycleActivityPrinter } from "./lifecycle-activity.ts";
import type { ActivityPrinter } from "./task-activity.ts";
import type { ToolActivityPrinter } from "./tool-activity.ts";
import { Effect, Redacted, Schema } from "effect";
import { isTerminalTurnStatus, TURN_STATUS } from "../../constants/turn-status.ts";
import { ServerError } from "../../errors/index.ts";
import { wsFleetTurnPath } from "../../lib/api-paths.ts";
import { isRecord, isString } from "../../lib/guards.ts";
import { HttpClient } from "../../services/http-client.ts";
import { Output } from "../../services/output.ts";
import { AttemptOutput } from "./attempt-output.ts";

export interface TurnReplySink {
  readonly chunk: (raw: string) => void;
  readonly complete: (raw: unknown, fallback: unknown) => void;
  readonly reset: () => void;
  readonly flush: () => void;
}

export interface TurnPresentation {
  readonly activity: ActivityPrinter;
  readonly tools: ToolActivityPrinter;
  readonly lifecycle: LifecycleActivityPrinter;
}

export interface TurnFrameHandlerInput {
  readonly printLine: (line: string) => void;
  readonly reply: TurnReplySink;
  readonly turnId: string;
  readonly presentation: TurnPresentation;
}

export interface TurnCompleteSignal {
  readonly status: string;
  readonly turnId: string;
}

export interface CompleteTurnOutcome {
  readonly kind: "complete";
  readonly status: string;
  readonly turnId?: string;
  readonly savedTurn?: Record<string, unknown>;
}

const KIND_HELLO = "hello" as const;
const KIND_CHUNK = "chunk" as const;
const KIND_CATCHING_UP = "catching_up" as const;
const KIND_TURN_RECEIVED = "turn_received" as const;
const KIND_TURN_COMPLETE = "turn_complete" as const;
const CONTINUATION_ACTOR_PREFIX = "continuation:" as const;
const CONTINUATION_EVENT_TYPE = "continuation" as const;
const FIELD_STATUS = "status" as const;
const FIELD_TEXT = "text" as const;
const FIELD_ACTOR = "actor" as const;
const FIELD_EVENT_TYPE = "event_type" as const;
const FIELD_CONTINUED_BY = "continued_by_turn_id" as const;

const ContinuedTurnSchema = Schema.Struct({
  turn_id: Schema.String,
  continued_by_turn_id: Schema.optional(Schema.NullOr(Schema.String)),
});

export const readContinuedByTurnId = (raw: unknown): string | undefined => {
  const decoded = Schema.decodeUnknownOption(ContinuedTurnSchema)(raw);
  if (decoded._tag !== "Some") return undefined;
  const next = decoded.value.continued_by_turn_id;
  return isString(next) && next.length > 0 ? next : undefined;
};

export const createTurnFrameHandler = (
  handlers: TurnFrameHandlerInput,
  onComplete: (signal: TurnCompleteSignal) => void,
): StreamGetCallback => {
  const state: ChainState = {
    activeTurnId: handlers.turnId,
    attempt: createAttempt(handlers),
    seenNonHello: false,
    expectOpeningCatchup: false,
    seenTurns: new Set<string>([handlers.turnId]),
    continuations: new Map<string, string>(),
    trackedChildren: new Set<string>(),
    bufferedFrames: new Map<string, SseFrame[]>(),
  };

  const handleOne = (event: SseFrame): boolean => {
    const queue: SseFrame[] = [event];
    for (let i = 0; i < queue.length; i++) {
      const current = queue[i];
      if (!current) continue;
      const gap = checkHandshakeOrGap(current, state);
      if (gap === "stop") return false;
      if (gap === "skip") continue;
      const payload = current.data;
      if (!isRecord(payload)) continue;
      if (current.type === KIND_TURN_RECEIVED) {
        recordContinuation(payload, state);
        continue;
      }
      const frameTurnId = payload["turn_id"];
      if (frameTurnId !== state.activeTurnId) {
        bufferChildFrame(frameTurnId, current, state);
        continue;
      }
      const step = applyActiveFrame(handlers, state, current, payload, onComplete);
      if (step.stop) return false;
      if (step.replay) queue.push(...step.replay);
    }
    return true;
  };

  return (event) => (handleOne(event) ? undefined : false);
};

// Reconciles a `waiting` turn that ended on SSE without a saved snapshot: if
// Postgres already recorded `continued_by_turn_id` (e.g. best-effort NATS
// dropped the continuation frame), hands off to `pollNext`; otherwise keeps
// the fetched snapshot so `readSteeredWork` avoids a second read.
export const reconcileWaitingOutcome = <T extends CompleteTurnOutcome | { readonly kind: "timeout" }>(
  wsId: string,
  fleetId: string,
  turnId: string,
  outcome: CompleteTurnOutcome,
  token: Redacted.Redacted<string>,
  onToolTrace: (trace: unknown) => void,
  pollNext: (nextTurnId: string) => Effect.Effect<T, CliError, HttpClient | Output>,
  signal?: AbortSignal,
): Effect.Effect<{ readonly turnId: string; readonly outcome: CompleteTurnOutcome | T }, CliError, HttpClient | Output> =>
  Effect.gen(function* () {
    if (outcome.status !== TURN_STATUS.WAITING || outcome.savedTurn !== undefined || signal?.aborted) {
      return { turnId, outcome };
    }
    const http = yield* HttpClient;
    const output = yield* Output;
    const saved = yield* http.request<unknown>({ path: wsFleetTurnPath(wsId, fleetId, turnId), token, signal }).pipe(
      Effect.catch((error) => {
        if (error instanceof ServerError && (error.status === 401 || error.status === 403)) return Effect.fail(error);
        if (signal?.aborted) return Effect.succeed(null);
        return output.warn("Continuation status could not be refreshed; keeping paused turn state.").pipe(Effect.as(null));
      }),
    );
    if (!isRecord(saved) || saved["turn_id"] !== turnId) return { turnId, outcome };
    onToolTrace(saved["tool_calls"]);
    const nextTurnId = readContinuedByTurnId(saved);
    if (nextTurnId && nextTurnId !== turnId) {
      const polled = yield* pollNext(nextTurnId);
      const settledTurnId = polled.kind === "complete" ? (polled.turnId ?? nextTurnId) : nextTurnId;
      return { turnId: settledTurnId, outcome: polled };
    }
    return { turnId, outcome: { ...outcome, savedTurn: saved } };
  });

interface ChainState {
  activeTurnId: string;
  attempt: AttemptOutput;
  seenNonHello: boolean;
  expectOpeningCatchup: boolean;
  readonly seenTurns: Set<string>;
  readonly continuations: Map<string, string>;
  readonly trackedChildren: Set<string>;
  readonly bufferedFrames: Map<string, SseFrame[]>;
}

const checkHandshakeOrGap = (event: SseFrame, state: ChainState): "continue" | "skip" | "stop" => {
  if (event.type === "access_revoked") return "stop";
  if (event.type === KIND_HELLO && !state.seenNonHello) {
    state.expectOpeningCatchup = true;
    return "skip";
  }
  if (event.type === KIND_CATCHING_UP) {
    const openingZero = state.expectOpeningCatchup && isRecord(event.data) && event.data["dropped"] === 0;
    state.expectOpeningCatchup = false;
    state.seenNonHello = true;
    return openingZero ? "skip" : "stop";
  }
  state.expectOpeningCatchup = false;
  state.seenNonHello = true;
  return "continue";
};

const createAttempt = (handlers: TurnFrameHandlerInput): AttemptOutput => {
  const { activity, tools, lifecycle } = handlers.presentation;
  return new AttemptOutput(handlers.printLine, () => {
    activity.reset();
    tools.reset();
    lifecycle.reset();
    handlers.reply.reset();
  });
};

const applyActiveFrame = (
  handlers: TurnFrameHandlerInput,
  state: ChainState,
  event: SseFrame,
  payload: Record<string, unknown>,
  onComplete: (signal: TurnCompleteSignal) => void,
): { readonly stop: boolean; readonly replay?: readonly SseFrame[] } => {
  const { activity, tools, lifecycle } = handlers.presentation;
  if (!state.attempt.accept(event.type, payload)) return { stop: false };
  if (activity.frame(event.type, payload) || lifecycle.frame(event.type, payload) || tools.frame(event.type, payload)) {
    return { stop: false };
  }
  if (event.type === KIND_CHUNK) {
    if (!state.attempt.inSequence(payload)) return { stop: true };
    const kind = payload["text_kind"];
    if ((kind === "answer" || kind === undefined) && isString(payload[FIELD_TEXT])) handlers.reply.chunk(payload[FIELD_TEXT]);
    return { stop: false };
  }
  if (event.type !== KIND_TURN_COMPLETE) return { stop: false };
  const status = payload[FIELD_STATUS];
  const reply = payload["final_reply"];
  // End the live tail without claiming completion. The caller reads the saved turn.
  if (!isString(status) || !isTerminalTurnStatus(status) || (reply != null && !isString(reply))) return { stop: true };
  const nextTurnId =
    status === TURN_STATUS.WAITING ? resolveNextTurnId(payload, state.activeTurnId, state.continuations) : undefined;
  if (nextTurnId && !state.seenTurns.has(nextTurnId)) {
    const prevChild = state.continuations.get(state.activeTurnId);
    state.continuations.delete(state.activeTurnId);
    if (prevChild && prevChild !== nextTurnId) {
      state.trackedChildren.delete(prevChild);
      state.bufferedFrames.delete(prevChild);
    }
    state.trackedChildren.delete(nextTurnId);
    state.seenTurns.add(nextTurnId);
    handlers.reply.complete(undefined, payload["effort_fallback"]);
    state.activeTurnId = nextTurnId;
    handlers.reply.reset();
    state.attempt = createAttempt(handlers);
    const replay = state.bufferedFrames.get(nextTurnId);
    state.bufferedFrames.delete(nextTurnId);
    return replay ? { stop: false, replay } : { stop: false };
  }
  handlers.reply.complete(reply, payload["effort_fallback"]);
  onComplete({ status, turnId: state.activeTurnId });
  return { stop: true };
};

const recordContinuation = (payload: Record<string, unknown>, state: ChainState): void => {
  if (payload[FIELD_EVENT_TYPE] !== CONTINUATION_EVENT_TYPE) return;
  const actor = payload[FIELD_ACTOR];
  const childTurnId = payload["turn_id"];
  if (!isString(actor) || !actor.startsWith(CONTINUATION_ACTOR_PREFIX) || !isString(childTurnId)) {
    return;
  }
  const parentTurnId = actor.slice(CONTINUATION_ACTOR_PREFIX.length);
  if (parentTurnId.length === 0 || childTurnId.length === 0) return;
  const inChain = parentTurnId === state.activeTurnId || state.trackedChildren.has(parentTurnId);
  if (!inChain || state.seenTurns.has(childTurnId) || state.continuations.has(parentTurnId)) return;
  state.continuations.set(parentTurnId, childTurnId);
  state.trackedChildren.add(childTurnId);
};

const bufferChildFrame = (frameTurnId: unknown, event: SseFrame, state: ChainState): void => {
  if (!isString(frameTurnId) || !state.trackedChildren.has(frameTurnId)) return;
  const list = state.bufferedFrames.get(frameTurnId);
  if (list) list.push(event);
  else state.bufferedFrames.set(frameTurnId, [event]);
};

const resolveNextTurnId = (
  payload: Record<string, unknown>,
  activeTurnId: string,
  continuations: ReadonlyMap<string, string>,
): string | undefined => {
  const wireNext = payload[FIELD_CONTINUED_BY];
  if (isString(wireNext) && wireNext.length > 0) return wireNext;
  return continuations.get(activeTurnId);
};
