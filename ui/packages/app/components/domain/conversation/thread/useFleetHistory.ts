import { useCallback, useEffect, useRef, useState } from "react";
import { z } from "zod";
import { steerMessagesUrl } from "@/lib/api/fleets-types";
import { liveRequest } from "@/lib/api/live-request";
import { TurnRowSchema, TurnsPageSchema, type TurnRow } from "@/lib/api/turn-history-schema";

// The message endpoint includes text and tool receipts alongside the list fields.
const HistoryPage = TurnsPageSchema.extend({items: z.array(TurnRowSchema.loose())});

export function useFleetHistory(workspaceId: string, fleetId: string, initialCursor: string | null | undefined,
  merge: (rows: TurnRow[]) => void, canRead: boolean) {
  const [page, setPage] = useState<{cursor?: string | null; failed?: boolean}>({});
  const cursor = page.cursor === undefined ? initialCursor : page.cursor;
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
      setPage({cursor: next.next_cursor === cursor ? null : next.next_cursor});
      merge(next.items);
    } catch {
      if (!signal.aborted) setPage(previous => ({...previous, failed: true}));
    }
  }, [workspaceId, fleetId, cursor, merge]);

  return {hasEarlier: Boolean(canRead && cursor), load, failed: Boolean(canRead && page.failed)};
}
