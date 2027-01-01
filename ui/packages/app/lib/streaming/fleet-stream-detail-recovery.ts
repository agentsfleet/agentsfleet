// Reading a turn's saved row after the stream failed to carry its ending:
// the retry cadence, what counts as gone, and how a read lands on the rows.
// Split from the reply registry so each file stays under the length gate; the
// registry owns the reader and passes it in, so this module holds no state.

import type { ActionResult } from "@/lib/actions/with-token";
import type { TurnDetail } from "@/lib/api/turns";
import { HTTP_STATUS_NOT_FOUND } from "@/lib/api/errors";
import { parsePayload, usesSavedReceipt } from "@/lib/turns/turn-payload";
import type { MessageRole } from "@/lib/turns/turn-summary";
import type { FleetFacts } from "@/lib/turns/run-summary";
import type { Entry } from "./fleet-stream-entry";
import { AGENTSFLEET_TURN_STATUS, carriesBody, TERMINAL_STATUSES, type FleetTurn } from "./fleet-stream-row";
import { waitForRetry } from "./fleet-stream-reconnect";
import { mergeBackfill } from "./fleet-stream-frames";
import { applyFinalReply, applyReplyGone } from "./fleet-stream-reply-frames";

/** A write to an entry's rows, with what the same frame said about its fleet. */
export type ApplyTurns = (next: (prev: FleetTurn[]) => FleetTurn[], facts: Partial<FleetFacts>, replyTurnId?: string) => void;

/** Reads one turn's saved detail when a streamed reply needs its final text. */
export type TurnDetailReader = (workspaceId: string, fleetId: string, turnId: string, owner: AbortSignal) => Promise<ActionResult<TurnDetail>>;

const TRANSIENT_MAX_RETRY_MS = 5_000;
const FINAL_REPLY_RETRY_MS = [100, 300, TRANSIENT_MAX_RETRY_MS] as const;
const PERMANENT_DETAIL_RETRY_MS = 60_000;
// A read answered 404 or 410 names a turn that no longer exists. Recovery
// reads only turns whose row the stream or a list read already showed, so it
// ends on either; the stall watch asks `isGone`, since its turn may still be
// queued. The other permanent statuses can heal — a fresh session, a repaired
// row — so recovery backs off on them.
const HTTP_STATUS_GONE = 410;
const TURN_GONE_STATUSES: ReadonlySet<number> = new Set([HTTP_STATUS_NOT_FOUND, HTTP_STATUS_GONE]);
const OPERATOR_ROLE: MessageRole = "user";
const PERMANENT_DETAIL_STATUSES: ReadonlySet<number> = new Set([400, 401, 403, 422]);

/** Reads an ended turn's saved row until it answers: at a short cadence
 * through transient failures, a minute apart through a stale session, and not
 * at all once the turn is gone. One read loop per turn at a time. */
export function recoverFinalReply(
  entry: Entry,
  fleetId: string,
  turnId: string,
  apply: ApplyTurns,
  isCurrent: () => boolean,
  read: TurnDetailReader | null,
): void {
  if (read === null || !isCurrent()) return;
  if (entry.replyRecoveries.has(turnId)) return;
  const recovery = new AbortController();
  entry.replyRecoveries.set(turnId, recovery);
  const onRead = (detail: TurnDetail) => {
    apply((prev) => applyDetail(prev, detail), {});
    entry.replyGaps.delete(turnId);
  };
  // Keep the draft unavailable once the turn is gone.
  const onGone = () => apply((prev) => applyReplyGone(prev, turnId), {});
  void readUntilAnswered(entry, fleetId, turnId, isCurrent, read, recovery.signal, onRead, onGone)
    .catch(() => {})
    .finally(() => {
      if (entry.replyRecoveries.get(turnId) === recovery) entry.replyRecoveries.delete(turnId);
    });
}

export function cancelSavedReads(entry: Entry, turnId: string): void {
  entry.replyRecoveries.get(turnId)?.abort();
  entry.replyRecoveries.delete(turnId);
  entry.traceReads.get(turnId)?.abort();
  entry.traceReads.delete(turnId);
}

export function hasSavedReply(entry: Entry, id: string): boolean {
  const turn = entry.snapshot.turns.findLast(turn => turn.id === id);
  return turn?.savedReply === true && parsePayload(turn.custom?.requestJson) !== null;
}

// A terminal /messages row can carry the same bodies and trace as /turns/:id.
// A late 404 must not erase that answer. Partial rows still need a read.
export function settleSavedReply(entry: Entry, id: string): void {
  if (!entry.replyGaps.has(id) && !entry.replyStreams.has(id) && !entry.replyRecoveries.has(id) && !entry.traceReads.get(id)) return;
  if (!hasSavedReply(entry, id)) return;
  endWatch(entry, id);
  closeLivePass(entry, id);
  cancelSavedReads(entry, id);
  entry.replyGaps.delete(id);
  entry.completedReplies.add(id);
}

// The read loop every recovery shares: how soon it asks again, and when it
// stops. A read that throws is tried again, since a transient failure clears
// while the live stream stays up; a stale session or a repairable row is asked
// a minute apart, without request churn; a gone turn ends it, told to the
// caller that has something to mark. An update that throws ends it too, and
// the caller contains the rejection.
async function readUntilAnswered(
  entry: Entry,
  fleetId: string,
  turnId: string,
  isCurrent: () => boolean,
  read: TurnDetailReader,
  signal: AbortSignal,
  onRead: (detail: TurnDetail) => void,
  onGone?: () => void,
): Promise<void> {
  // A completion before fenced output has no attempt to distinguish sessions.
  const session = entry.savedReads.signal;
  const fence = entry.replyAttempts.get(turnId);
  const current = () => !signal.aborted && !session.aborted && isCurrent() && entry.replyAttempts.get(turnId) === fence;
  for (let attempt = 0; current(); attempt += 1) {
    let retryMs: number = FINAL_REPLY_RETRY_MS[attempt] ?? TRANSIENT_MAX_RETRY_MS;
    const result = await read(entry.workspaceId, fleetId, turnId, signal).catch(() => null);
    if (!current()) return;
    if (result !== null) {
      if (result.ok) {
        onRead(result.data);
        return;
      }
      if (result.status !== undefined && TURN_GONE_STATUSES.has(result.status)) {
        onGone?.();
        return;
      }
      if (result.status !== undefined && PERMANENT_DETAIL_STATUSES.has(result.status)) retryMs = PERMANENT_DETAIL_RETRY_MS;
    }
    await waitForRetry(signal, retryMs);
  }
}

// A turn that started and ended while the stream was away arrives as a list
// row, which carries neither the operator's message nor the fleet's answer, and
// no later list read can supply them. Its saved row is read once for them. A
// message a frame carried only the head of counts as missing.
export function readMissingBodies(
  entry: Entry,
  fleetId: string,
  turnId: string,
  apply: ApplyTurns,
  isCurrent: () => boolean,
  read: TurnDetailReader | null,
): void {
  const shown = entry.snapshot.turns.find((turn) => turn.id === turnId);
  if (shown === undefined) return;
  const missingMessage = shown.textTrimmed === true || (shown.role === OPERATOR_ROLE && shown.text.length === 0) ||
    (usesSavedReceipt(shown.actor) && !carriesBody(shown.custom?.requestJson));
  if (!missingMessage && shown.reply.length > 0) return;
  if (read === null || entry.bodyReads.has(turnId)) return;
  entry.bodyReads.add(turnId);
  recoverFinalReply(entry, fleetId, turnId, apply, isCurrent, read);
}

// A 410 is final. A 404 is final only for a turn whose row existed.
function isGone(wasOpen: boolean, status: number | undefined): boolean {
  if (status === HTTP_STATUS_GONE) return true;
  return status === HTTP_STATUS_NOT_FOUND && wasOpen;
}

export function endWatch(entry: Entry, turnId: string): void {
  entry.replyHeard.delete(turnId);
  entry.replyExists.delete(turnId);
}

/** Read a stalled reply once for this entry, even when recovery paths overlap. */
export async function settleFromDetail(
  entry: Entry, fleetId: string, turnId: string, apply: ApplyTurns, isCurrent: () => boolean,
  read: TurnDetailReader | null, signal = entry.savedReads.signal,
): Promise<void> {
  if (read === null || !isCurrent()) return;
  const pending = entry.runningReads.get(turnId);
  if (pending !== undefined) return pending;
  const attempt = entry.replyAttempts.get(turnId);
  // Revocation can clear the read map while keeping the entry cached.
  const owns = () => isCurrent() && entry.runningReads.get(turnId) === reading && entry.replyAttempts.get(turnId) === attempt;
  const reading = readRunningDetail(entry, fleetId, turnId, apply, owns, read, signal);
  entry.runningReads.set(turnId, reading);
  try {
    await reading;
  } finally {
    if (entry.runningReads.get(turnId) === reading) entry.runningReads.delete(turnId);
  }
}

function awaitingReply(entry: Entry, turnId: string): boolean {
  const status = entry.snapshot.turns.find((turn) => turn.id === turnId)?.status;
  return status === AGENTSFLEET_TURN_STATUS.RECEIVED || status === AGENTSFLEET_TURN_STATUS.FOLDED;
}

async function readRunningDetail(
  entry: Entry, fleetId: string, turnId: string, apply: ApplyTurns, isCurrent: () => boolean,
  read: TurnDetailReader, signal: AbortSignal,
): Promise<void> {
  if (!awaitingReply(entry, turnId)) {
    endWatch(entry, turnId);
    return;
  }
  // A received frame can overtake a 404 issued while the send was still queued.
  const wasOpen = entry.replyExists.has(turnId);
  const result = await read(entry.workspaceId, fleetId, turnId, signal).catch(() => null);
  if (!isCurrent() || entry.completedReplies.has(turnId) || !awaitingReply(entry, turnId)) return;
  if (!result?.ok) {
    if (isGone(wasOpen, result?.status)) {
      endWatch(entry, turnId);
      closeLivePass(entry, turnId);
      apply((prev) => applyReplyGone(prev, turnId), {});
    }
    return;
  }
  const detail = result.data;
  if (!TERMINAL_STATUSES.has(detail.status)) {
    entry.replyExists.add(turnId);
    apply((prev) => mergeBackfill(prev, [detail]), {});
    return;
  }
  endWatch(entry, turnId);
  closeLivePass(entry, turnId);
  apply((prev) => applyDetail(prev, detail), {});
}

/**
 * Reads a settled turn again for its saved trace, when its turn had to close
 * a call it never heard end, or for the whole of a message its frames carried
 * only the head of (`textTrimmed`). One read loop per turn, however often its
 * completion repeats, at the final reply's cadence: a read that fails once
 * must not leave the guess standing as "interrupted" when the saved row says
 * the call went fine. The answer is already on screen, so a gone turn marks
 * nothing; the loop just ends.
 */
export function refreshSavedTrace(
  entry: Entry,
  fleetId: string,
  turnId: string,
  apply: ApplyTurns,
  isCurrent: () => boolean,
  read: TurnDetailReader | null,
): void {
  if (read === null || entry.traceReads.has(turnId)) return;
  const trace = new AbortController();
  entry.traceReads.set(turnId, trace);
  const onRead = (detail: TurnDetail) => apply((prev) => mergeBackfill(prev, [detail]), {});
  void readUntilAnswered(entry, fleetId, turnId, isCurrent, read, trace.signal, onRead)
    .catch(() => {})
    .finally(() => {
      if (entry.traceReads.get(turnId) === trace) entry.traceReads.set(turnId, null);
    });
}

// A saved row over the live one: its status and figures, then its answer.
export function applyDetail(prev: FleetTurn[], detail: TurnDetail): FleetTurn[] {
  return applyFinalReply(mergeBackfill(prev, [detail]), detail);
}

/** Ends a turn's live pass: its decoder and its expected sequence. */
export function closeLivePass(entry: Entry, turnId: string): void {
  entry.replyStreams.get(turnId)?.dispose();
  entry.replyStreams.delete(turnId);
}
