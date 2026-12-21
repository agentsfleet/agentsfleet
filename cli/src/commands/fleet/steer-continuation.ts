// Follows automatic continuation turns when a steered turn pauses in `waiting`
// with no human-facing question text (for example, one or more auto-approved
// access requests that immediately queue resuming turns).

import type { CliError } from "../../errors/index.ts";
import type { PolledSteerOutcome, TurnTailHandle } from "./steer-turns.ts";
import { Effect, Redacted } from "effect";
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

const CONTINUATION_PAGE_LIMIT = 5;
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
  outcome: Extract<PolledSteerOutcome, { readonly kind: typeof STATUS_COMPLETE }>,
  token: Redacted.Redacted<string>,
  tail: TurnTailHandle,
  signal?: AbortSignal,
): Effect.Effect<SettledTurnResult, CliError, HttpClient | Output> =>
  Effect.gen(function* () {
    const http = yield* HttpClient;
    const output = yield* Output;
    const seen = new Set<string>([turnId]);
    let currentTurnId = turnId;
    let currentOutcome: PolledSteerOutcome = outcome;

    for (let hop = 0; hop < MAX_CONTINUATION_HOPS; hop += 1) {
      if (currentOutcome.kind !== STATUS_COMPLETE || currentOutcome.status !== TURN_STATUS.WAITING || signal?.aborted) {
        break;
      }
      const saved =
        currentOutcome.savedTurn ??
        (yield* readOptional(
          http.request<unknown>({ path: wsFleetTurnPath(wsId, fleetId, currentTurnId), token, signal, timeoutMs: 5000 }),
          output,
          signal,
        ));
      if (currentOutcome.savedTurn === undefined && isRecord(saved)) {
        tail.presentation.tools.history(saved["tool_calls"]);
      }
      if (isRecord(saved) && isString(saved["response_text"]) && saved["response_text"].trim().length > 0) {
        currentOutcome = { ...currentOutcome, savedTurn: saved };
        break;
      }
      const listing = yield* readOptional(
        http.request<unknown>({
          path: `${wsFleetTurnsPath(wsId, fleetId)}?limit=${CONTINUATION_PAGE_LIMIT}`,
          token,
          signal,
          timeoutMs: 5000,
        }),
        output,
        signal,
      );
      const nextTurnId = findResumingTurnId(listing, currentTurnId);
      if (!nextTurnId || seen.has(nextTurnId)) {
        if (isRecord(saved)) currentOutcome = { ...currentOutcome, savedTurn: saved };
        break;
      }
      seen.add(nextTurnId);
      currentTurnId = nextTurnId;
      currentOutcome = yield* pollTurnTerminal(wsId, fleetId, nextTurnId, token, signal, tail.presentation);
    }

    return { turnId: currentTurnId, outcome: currentOutcome };
  });

const readOptional = (
  request: Effect.Effect<unknown, CliError>,
  output: Output,
  signal?: AbortSignal,
): Effect.Effect<unknown, CliError> =>
  request.pipe(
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
  listing: unknown,
  pausedTurnId: string,
): string | undefined => {
  if (!isRecord(listing) || !Array.isArray(listing["items"])) return undefined;
  for (const item of listing["items"]) {
    if (!isRecord(item)) continue;
    if (item["resumes_turn_id"] === pausedTurnId && isString(item["turn_id"])) {
      return item["turn_id"];
    }
  }
  return undefined;
};
