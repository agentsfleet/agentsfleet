// Event-driven SSE frame handler and lossless waiting-turn reconciliation for
// steered turns and their auto-approved continuation chains. Stays on the same
// open SSE stream via `turn_received` (`actor: "continuation:<id>"`) or
// `turn_complete.continued_by_turn_id`, guarding cycles with `seenTurns`.

import type { CliError } from "../../errors/index.ts";
import type { StreamGetCallback } from "../../lib/sse.ts";
import type { LifecycleActivityPrinter } from "./lifecycle-activity.ts";
import type { ActivityPrinter } from "./task-activity.ts";
import type { ToolActivityPrinter } from "./tool-activity.ts";
import { Effect, Redacted, Schema } from "effect";
import { TURN_STATUS } from "../../constants/turn-status.ts";
import { ServerError } from "../../errors/index.ts";
import { wsFleetTurnPath } from "../../lib/api-paths.ts";
import { isRecord, isString } from "../../lib/guards.ts";
import { HttpClient } from "../../services/http-client.ts";
import { Output } from "../../services/output.ts";
import { AttemptOutput } from "./attempt-output.ts";

export interface TurnReplySink {
  readonly chunk: (raw: string) => void;
  readonly complete: (raw: unknown) => void;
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

const KIND_CHUNK = "chunk" as const;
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

const createAttempt = (handlers: TurnFrameHandlerInput): AttemptOutput => {
  const { activity, tools, lifecycle } = handlers.presentation;
  return new AttemptOutput(handlers.printLine, () => {
    activity.reset();
    tools.reset();
    lifecycle.reset();
    handlers.reply.reset();
  });
};

export const createTurnFrameHandler = (
  handlers: TurnFrameHandlerInput,
  onComplete: (signal: TurnCompleteSignal) => void,
): StreamGetCallback => {
  const { activity, tools, lifecycle } = handlers.presentation;
  const { reply } = handlers;
  let activeTurnId = handlers.turnId;
  const seenTurns = new Set<string>([handlers.turnId]);
  const continuations = new Map<string, string>();
  let attempt = createAttempt(handlers);

  return (event) => {
    const payload = event.data;
    if (!isRecord(payload)) return undefined;
    if (event.type === KIND_TURN_RECEIVED) recordContinuation(payload, continuations);
    if (payload["turn_id"] !== activeTurnId || !attempt.accept(event.type, payload)) return undefined;
    if (activity.frame(event.type, payload) || lifecycle.frame(event.type, payload) || tools.frame(event.type, payload)) {
      return undefined;
    }
    if (event.type === KIND_CHUNK && payload["text_kind"] !== "reasoning" && isString(payload[FIELD_TEXT])) {
      reply.chunk(payload[FIELD_TEXT]);
      return undefined;
    }
    if (event.type !== KIND_TURN_COMPLETE) return undefined;
    const status = isString(payload[FIELD_STATUS]) ? payload[FIELD_STATUS] : "unknown";
    const nextTurnId =
      status === TURN_STATUS.WAITING ? resolveNextTurnId(payload, activeTurnId, continuations) : undefined;
    if (nextTurnId && !seenTurns.has(nextTurnId)) {
      seenTurns.add(nextTurnId);
      activeTurnId = nextTurnId;
      reply.flush();
      attempt = createAttempt(handlers);
      return undefined;
    }
    reply.complete(payload["final_reply"]);
    onComplete({ status, turnId: activeTurnId });
    return false;
  };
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
    if (isRecord(saved)) onToolTrace(saved["tool_calls"]);
    const nextTurnId = readContinuedByTurnId(saved);
    if (nextTurnId && nextTurnId !== turnId) {
      const polled = yield* pollNext(nextTurnId);
      const settledTurnId = polled.kind === "complete" ? (polled.turnId ?? nextTurnId) : nextTurnId;
      return { turnId: settledTurnId, outcome: polled };
    }
    const savedTurn = isRecord(saved) ? saved : undefined;
    return { turnId, outcome: savedTurn ? { ...outcome, savedTurn } : outcome };
  });

const recordContinuation = (
  payload: Record<string, unknown>,
  continuations: Map<string, string>,
): void => {
  if (payload[FIELD_EVENT_TYPE] !== CONTINUATION_EVENT_TYPE) return;
  const actor = payload[FIELD_ACTOR];
  const childTurnId = payload["turn_id"];
  if (!isString(actor) || !actor.startsWith(CONTINUATION_ACTOR_PREFIX) || !isString(childTurnId)) {
    return;
  }
  const parentTurnId = actor.slice(CONTINUATION_ACTOR_PREFIX.length);
  if (parentTurnId.length > 0 && childTurnId.length > 0) {
    continuations.set(parentTurnId, childTurnId);
  }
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
