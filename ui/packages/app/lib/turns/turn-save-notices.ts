import type { FleetTurn } from "@/lib/streaming/fleet-stream-row";
import { FLEET_ACTIVITY, readFleetActivity } from "./fleet-activity";
import { SAVE_ACTIVITY } from "./save-activity";

export const SAVE_NOTICE_RESUMED_META = "saveNoticeResumed";

/** Fold the same receipts after a live catch-up or a history read. The entry stays at the refusal's turn. */
export function turnSaveNotices(turns: readonly FleetTurn[]): ReadonlyMap<string, boolean | null> {
  const receipts = turns.flatMap(turn => {
    if (turn.status !== FLEET_ACTIVITY.status || !turn.custom?.requestJson) return [];
    const activity = readFleetActivity(turn.custom.requestJson);
    return activity?.kind === SAVE_ACTIVITY.refused || activity?.kind === SAVE_ACTIVITY.resumed
      ? [{turn, activity}] : [];
  });
  // Match the history's created_at and ID ordering even when two receipts share a timestamp.
  receipts.sort((a, b) => a.turn.createdAt.getTime() - b.turn.createdAt.getTime()
    || a.turn.id.localeCompare(b.turn.id));

  const entries = new Map<string, boolean | null>();
  const active = new Map<string, string>();
  const seen = new Set<string>();
  for (const {turn, activity} of receipts) {
    entries.set(turn.id, null);
    const owner = `${activity.scope}:${activity.durable_task_id ?? ""}`;
    if (activity.kind === SAVE_ACTIVITY.resumed) {
      const refusalId = active.get(owner);
      if (refusalId !== undefined) entries.set(refusalId, true);
      active.delete(owner);
      continue;
    }
    const streak = `${owner}:${activity.first_refused_at}`;
    if (seen.has(streak)) continue;
    seen.add(streak);
    active.set(owner, turn.id);
    entries.set(turn.id, false);
  }
  return entries;
}
