import type { LiveFrame } from "@/lib/api/turns";
import type { FRAME_KIND } from "@/lib/api/turns-types";
import { advancesContext, readContextProgress } from "../context-progress";
import { startWaiting } from "./fleet-stream-admitted";
import { AGENTSFLEET_TURN_STATUS, type FleetTurn } from "./fleet-stream-row";

/** A status hint can affect only its already-running row, never durable history. */
export function applyContextProgress(prev: FleetTurn[], frame: Extract<LiveFrame, { kind: typeof FRAME_KIND.CONTEXT_PROGRESS }>): FleetTurn[] {
  const progress = readContextProgress({ generation: frame.generation, state: frame.state });
  const index = prev.findLastIndex(turn => turn.id === frame.turn_id);
  const current = prev[index];
  if (!progress || !current || current.status !== AGENTSFLEET_TURN_STATUS.RECEIVED
    || !advancesContext(current.contextProgress, progress)) return prev;
  const next = [...prev];
  next[index] = { ...startWaiting(current), awaitingActivity: undefined, contextProgress: progress, contextProgressHidden: undefined };
  return next;
}

/** A socket opening proves that it can receive events. Only a current turn
 * frame confirms that the reported work is still happening. Keep the context
 * progress frontier while withholding its in-progress hint. */
export function markUnconfirmedActivity(prev: FleetTurn[]): FleetTurn[] {
  let updated: FleetTurn[] | undefined;
  for (const [index, turn] of prev.entries()) {
    const active = turn.status === AGENTSFLEET_TURN_STATUS.RECEIVED || turn.status === AGENTSFLEET_TURN_STATUS.QUEUED;
    if (!active || (turn.awaitingActivity && (!turn.contextProgress || turn.contextProgressHidden))) continue;
    updated ??= [...prev];
    updated[index] = {...turn, awaitingActivity: true, contextProgressHidden: turn.contextProgress ? true : turn.contextProgressHidden};
  }
  return updated ?? prev;
}
