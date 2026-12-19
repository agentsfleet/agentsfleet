import type { TurnRow } from "@/lib/api/turns";
import { useCallback, useEffect, useRef, useState } from "react";
import { TERMINAL_STATUSES, type FleetTurn } from "@/lib/streaming/fleet-stream-row";
import { useFleetLists } from "@/components/domain/fleet/FleetListsProvider";

/** Refresh after a live or recovered completion. A history page only establishes a baseline for unfamiliar turns. */
export function useFleetListRefresh(turns: readonly FleetTurn[], initial: readonly TurnRow[], reconcile: (rows: TurnRow[]) => void) {
  const reload = useFleetLists()?.reload;
  const [baseline] = useState(() => {
    const known = new Map(initial.map(row => [row.turn_id, TERMINAL_STATUSES.has(row.status)]));
    // A retained stream may already contain older pages when the viewer returns.
    for (const turn of turns) if (!known.has(turn.id)) known.set(turn.id, TERMINAL_STATUSES.has(turn.status));
    return known;
  });
  const seen = useRef(baseline);
  useEffect(() => {
    if (!reload || !turns.length) return;
    let changed = false;
    const next = new Map<string, boolean>();
    for (const turn of turns) {
      const settled = TERMINAL_STATUSES.has(turn.status);
      if (settled && !seen.current.get(turn.id)) changed = true;
      next.set(turn.id, settled);
    }
    seen.current = next;
    if (changed) reload();
  }, [turns, reload]);
  return useCallback((rows: TurnRow[]) => {
    for (const row of rows) {
      if (!seen.current.has(row.turn_id)) seen.current.set(row.turn_id, TERMINAL_STATUSES.has(row.status));
    }
    reconcile(rows);
  }, [reconcile]);
}
