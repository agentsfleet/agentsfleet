import { mergeDurableTaskActivity, readDurableTaskActivityHistory } from "../task-activity";
import type { TurnDetail } from "@/lib/api/turns";
import { FRAME_KIND } from "@/lib/api/turns-types";
import { applyLiveFrame } from "./fleet-stream-frames";
import { OUTCOME, replyBodyFor } from "@/lib/turns/turn-summary";
import { AGENTSFLEET_TURN_STATUS, closeReasoningSpan, rowToTurn, withServedTrigger, type FleetTurn } from "./fleet-stream-row";
import type { ReplyDelta } from "./reply-stream-decoder";
import { startWaiting } from "./fleet-stream-admitted";

/** Fold already classified text; model protocol never enters the row. */
export function applyReplyDelta(
  prev: FleetTurn[],
  turnId: string,
  delta: ReplyDelta,
  nowMs: number = Date.now(),
): FleetTurn[] {
  const index = prev.findLastIndex((turn) => turn.id === turnId);
  const turn = prev[index];
  if (turn === undefined) {
    const opened = applyLiveFrame(prev, { text_kind: "answer", kind: FRAME_KIND.CHUNK, turn_id: turnId, text: delta.answer }, nowMs);
    return opened.map((turn) => turn.id === turnId
      ? stampReasoningSpan({ ...turn, reasoning: delta.reasoning, thinking: delta.thinking }, delta, nowMs)
      : turn);
  }
  const next = [...prev];
  next[index] = stampReasoningSpan({
    ...startWaiting(turn),
    awaitingActivity: undefined,
    reply: turn.reply + delta.answer,
    reasoning: (turn.reasoning ?? "") + delta.reasoning,
    thinking: delta.thinking,
    contextProgressHidden: turn.contextProgress ? true : undefined,
  }, delta, nowMs);
  return next;
}

/** Mark a streamed draft as awaiting its durable ending. */
export function applyReplyRecovery(
  prev: FleetTurn[],
  turnId: string,
  clearDraft: boolean,
  nowMs: number = Date.now(),
): FleetTurn[] {
  return prev.map((turn) => turn.id === turnId ? closeReasoningSpan({
    ...turn,
    reply: clearDraft ? "" : turn.reply,
    reasoning: clearDraft ? "" : turn.reasoning,
    thinking: false,
    replyRecovering: true,
    contextProgress: undefined,
  }, nowMs) : turn);
}

/** A turn whose saved row is gone settles with no answer and says why. The
 * unconfirmed draft is dropped, and a row still running ends as failed, so its
 * clock and its wait both stop. */
export function applyReplyGone(prev: FleetTurn[], turnId: string, nowMs: number = Date.now()): FleetTurn[] {
  return prev.map((turn) => turn.id === turnId ? closeReasoningSpan({
    ...turn,
    status: turn.status === AGENTSFLEET_TURN_STATUS.RECEIVED || turn.status === AGENTSFLEET_TURN_STATUS.FOLDED
      ? AGENTSFLEET_TURN_STATUS.AGENT_ERROR : turn.status,
    reply: "",
    thinking: false,
    replyRecovering: false,
    contextProgress: undefined,
    outcome: OUTCOME.REPLY_GONE,
  }, nowMs) : turn);
}

/** A completed tool-result pass gets its authoritative answer from the row. */
export function applyFinalReply(prev: FleetTurn[], detail: TurnDetail, nowMs: number = Date.now()): FleetTurn[] {
  const index = prev.findIndex((turn) => turn.id === detail.turn_id);
  const turn = prev[index];
  if (turn === undefined) return [...prev, rowToTurn(detail)];
  const activity = readDurableTaskActivityHistory(detail.durable_task_activity);
  const served = withServedTrigger(settleReply(turn, detail.response_text ?? "", nowMs), detail);
  const next = [...prev];
  next[index] = activity ? {...served, durableTaskActivity: mergeDurableTaskActivity(served.durableTaskActivity, activity)} : served;
  return next;
}

/** The completion frame carries the same saved answer as the detail route. */
export function applyFinalReplyText(
  prev: FleetTurn[],
  turnId: string,
  reply: string,
  nowMs: number = Date.now(),
): FleetTurn[] {
  const index = prev.findIndex((turn) => turn.id === turnId);
  const turn = prev[index];
  if (turn === undefined) return prev;
  const next = [...prev];
  next[index] = settleReply(turn, reply, nowMs);
  return next;
}

function settleReply(turn: FleetTurn, reply: string, nowMs: number): FleetTurn {
  // An interrupted run can lack a saved answer even after the reader
  // received partial text. An authoritative non-empty answer still wins.
  const interrupted = turn.status === AGENTSFLEET_TURN_STATUS.CANCELLED || turn.failureLabel === "transport_loss";
  const text = replyBodyFor({response_text: reply});
  return closeReasoningSpan({ ...turn, reply: interrupted && !text ? turn.reply : text,
    thinking: false, replyRecovering: false }, nowMs);
}

// The span opens on the first reasoning text and closes on the next answer
// text. A short prompt's model reasons, answers, then reasons again: that
// reopens the span, so the folded Thought counts every stretch, not the
// first. The decoder emits one non-empty kind per delta (`#emit`), so a delta
// without reasoning is answer text, and each end reads its own clock.
function stampReasoningSpan(turn: FleetTurn, delta: ReplyDelta, nowMs: number): FleetTurn {
  if (delta.reasoning.length === 0) return closeReasoningSpan(turn, nowMs);
  return turn.reasoningStartedAtMs === undefined ? { ...turn, reasoningStartedAtMs: nowMs } : reopenReasoningSpan(turn);
}

function reopenReasoningSpan(turn: FleetTurn): FleetTurn {
  const { reasoningEndedAtMs, ...open } = turn;
  return reasoningEndedAtMs === undefined ? turn : open;
}
