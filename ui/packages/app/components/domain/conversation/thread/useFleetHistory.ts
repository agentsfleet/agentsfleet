import { useCallback, useEffect, useRef, useState } from "react";
import { steerMessagesUrl } from "@/lib/api/fleets-types";
import { liveRequest } from "@/lib/api/live-request";
import { HistoryPage, type TurnRow } from "@/lib/api/turn-history-schema";

export function useFleetHistory(workspaceId: string, fleetId: string, initialCursor: string | null | undefined,
  merge: (rows: TurnRow[]) => void, canRead: boolean) {
  const [page, setPage] = useState<{cursor?: string | null; failed?: boolean}>({});
  const cursor = page.cursor === undefined ? initialCursor : page.cursor;
  // The owning thread is keyed by workspace, fleet and viewer. Only record
  // successful reads so a failed cursor remains available to Retry.
  const followed = useRef(new Set<string>());
  const owner = useRef<AbortController | null>(null);

  useEffect(() => {
    if (!canRead) return;
    const controller = new AbortController();
    owner.current = controller;
    return () => {owner.current = null; controller.abort();};
  }, [workspaceId, fleetId, canRead]);

  const load = useCallback(async () => {
    const signal = owner.current?.signal;
    if (!cursor || !signal) return;
    const query = new URLSearchParams({starting_after: cursor});
    try {
      const next = await liveRequest({path: `${steerMessagesUrl(workspaceId, fleetId)}?${query}`}, HistoryPage, signal);
      signal.throwIfAborted();
      if (next.items.some(row => row.workspace_id !== workspaceId || row.fleet_id !== fleetId)) throw new Error("History scope changed");
      const after = next.next_cursor;
      if (after !== null && (after === cursor || followed.current.has(after))) throw new Error("History cursor repeated");
      merge(next.items);
      followed.current.add(cursor);
      setPage({cursor: after});
    } catch {
      if (!signal.aborted) setPage(previous => ({...previous, failed: true}));
    }
  }, [workspaceId, fleetId, cursor, merge]);

  return {hasEarlier: Boolean(canRead && cursor), load, failed: Boolean(canRead && page.failed)};
}
