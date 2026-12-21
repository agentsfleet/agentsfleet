// Follows automatic continuation turns when a steered turn pauses in `waiting`
// with no human-facing question text (for example, one or more auto-approved
// access requests that immediately queue resuming turns).

import type { CliError } from "../../errors/index.ts";
import type { PolledSteerOutcome, TurnTailHandle } from "./steer-turns.ts";
import { Effect, Redacted, Schema } from "effect";
import { TURN_STATUS } from "../../constants/turn-status.ts";
import { ServerError } from "../../errors/index.ts";
import { wsFleetTurnPath, wsFleetTurnsPath } from "../../lib/api-paths.ts";
import { isRecord, isString } from "../../lib/guards.ts";
import { HttpClient } from "../../services/http-client.ts";
import { Output } from "../../services/output.ts";
import { pollTurnTerminal, STATUS_COMPLETE } from "./steer-turns.ts";

export interface SettledTurnResult {
  readonly turnId: string;
  readonly outcome: PolledSteerOutcome;
}

const SavedTurnContinuationSchema = Schema.Struct({
  turn_id: Schema.optional(Schema.NullOr(Schema.String)),
  status: Schema.optional(Schema.NullOr(Schema.String)),
  response_text: Schema.optional(Schema.NullOr(Schema.String)),
  tool_calls: Schema.optional(Schema.Unknown),
});

const TurnsListingItemSchema = Schema.Struct({
  turn_id: Schema.optional(Schema.NullOr(Schema.String)),
  resumes_turn_id: Schema.optional(Schema.NullOr(Schema.String)),
});

const TurnsListingSchema = Schema.Struct({
  items: Schema.Array(Schema.Unknown),
});

type SavedTurnRecord = Record<string, unknown>;
type CompleteOutcome = Extract<PolledSteerOutcome, { readonly kind: typeof STATUS_COMPLETE }>;
type ContinuationStep = {
  readonly outcome: CompleteOutcome;
  readonly nextTurnId: string | undefined;
};

// Owner-approved hop ceiling on chained auto-approved continuation turns
// (Indy, Dec 21, 2026), paired with `seen` cycle detection and `AbortSignal`.
const MAX_CONTINUATION_HOPS = 8;

/**
 * When `outcome` settled in `waiting` with no prompt text, checks whether the
 * daemon admitted an automatic continuation turn (`resumes_turn_id`) and polls
 * chained continuations to settlement so callers see the real final answer.
 */
export const followAutoContinuation = (
  wsId: string,
  fleetId: string,
  turnId: string,
  outcome: CompleteOutcome,
  token: Redacted.Redacted<string>,
  tail: TurnTailHandle,
  signal?: AbortSignal,
): Effect.Effect<SettledTurnResult, CliError, HttpClient | Output> =>
  Effect.gen(function* () {
    const seen = new Set<string>([turnId]);
    let currentTurnId = turnId;
    let currentOutcome: PolledSteerOutcome = outcome;

    for (let hop = 0; hop < MAX_CONTINUATION_HOPS; hop += 1) {
      if (
        currentOutcome.kind !== STATUS_COMPLETE ||
        currentOutcome.status !== TURN_STATUS.WAITING ||
        signal?.aborted
      ) {
        break;
      }
      const next: ContinuationStep = yield* stepContinuationHop(
        wsId,
        fleetId,
        currentTurnId,
        currentOutcome,
        token,
        tail,
        signal,
      );
      currentOutcome = next.outcome;
      if (!next.nextTurnId || seen.has(next.nextTurnId)) break;
      seen.add(next.nextTurnId);
      currentTurnId = next.nextTurnId;
      currentOutcome = yield* pollTurnTerminal(wsId, fleetId, next.nextTurnId, token, signal, tail.presentation);
    }

    return { turnId: currentTurnId, outcome: currentOutcome };
  });

const stepContinuationHop = (
  wsId: string,
  fleetId: string,
  currentTurnId: string,
  currentOutcome: CompleteOutcome,
  token: Redacted.Redacted<string>,
  tail: TurnTailHandle,
  signal?: AbortSignal,
): Effect.Effect<ContinuationStep, CliError, HttpClient | Output> =>
  Effect.gen(function* () {
    const http = yield* HttpClient;
    const output = yield* Output;
    const saved =
      currentOutcome.savedTurn ??
      (yield* readDecodedOptional(
        http.request<unknown>({ path: wsFleetTurnPath(wsId, fleetId, currentTurnId), token, signal }),
        SavedTurnContinuationSchema,
        output,
        signal,
      ));
    if (currentOutcome.savedTurn === undefined && saved !== null) {
      tail.presentation.tools.history(saved["tool_calls"]);
    }
    if (saved !== null && isString(saved["response_text"]) && saved["response_text"].trim().length > 0) {
      return { outcome: { ...currentOutcome, savedTurn: saved }, nextTurnId: undefined };
    }
    const listing = yield* readDecodedOptional(
      http.request<unknown>({
        path: wsFleetTurnsPath(wsId, fleetId),
        token,
        signal,
      }),
      TurnsListingSchema,
      output,
      signal,
    );
    const nextTurnId = findResumingTurnId(listing, currentTurnId);
    const updatedOutcome = saved !== null ? { ...currentOutcome, savedTurn: saved } : currentOutcome;
    return { outcome: updatedOutcome, nextTurnId };
  });

const readDecodedOptional = <S extends Schema.Top & { readonly DecodingServices: never }>(
  request: Effect.Effect<unknown, CliError>,
  schema: S,
  output: Output,
  signal?: AbortSignal,
): Effect.Effect<SavedTurnRecord | null, CliError> =>
  request.pipe(
    Effect.flatMap((raw) =>
      Schema.decodeUnknownEffect(schema)(raw).pipe(
        Effect.map(() => (isRecord(raw) ? raw : null)),
        Effect.catch(() => Effect.succeed(null)),
      ),
    ),
    Effect.catch((error) => {
      if (error instanceof ServerError && (error.status === 401 || error.status === 403)) {
        return Effect.fail(error);
      }
      if (signal?.aborted) return Effect.succeed(null);
      return output
        .warn("Continuation status could not be refreshed; keeping paused turn state.")
        .pipe(Effect.as(null));
    }),
  );

const findResumingTurnId = (
  listing: SavedTurnRecord | null,
  pausedTurnId: string,
): string | undefined => {
  if (!listing || !Array.isArray(listing["items"])) return undefined;
  for (const item of listing["items"]) {
    const decoded = Schema.decodeUnknownOption(TurnsListingItemSchema)(item);
    if (decoded._tag === "Some" && decoded.value.resumes_turn_id === pausedTurnId && isString(decoded.value.turn_id)) {
      return decoded.value.turn_id;
    }
  }
  return undefined;
};
