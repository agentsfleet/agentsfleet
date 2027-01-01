"use client";

import type { TurnRow } from "@/lib/api/turns";
import type {Schedule} from "@/lib/api/schedule-types";
import type {RunFigures} from "@/lib/turns/run-summary";
import {cn} from "@agentsfleet/design-system";
import { useFleetLists } from "@/components/domain/fleet/FleetListsProvider";
import { useCallback, useMemo, useSyncExternalStore } from "react";
import { nextFleetWakeup } from "@/lib/api/schedule-status";
import { useOptionalFleetStreams } from "../stream/FleetStreamProvider";
import { CONNECTION_STATUS } from "../stream/useFleetTurnStream";

const NO_TURNS: TurnRow[] = [];

/** The same identity-owned registry as the thread; no separate API reader. */
export function FleetHeaderStatus({workspaceId, fleetId, initial, schedules = [], latestRun}: {workspaceId: string; fleetId: string; initial: number; schedules?: readonly Schedule[]; latestRun?: RunFigures | null}) {
  const streams = useOptionalFleetStreams();
  const live = useFleetLists()?.schedules;
  const rows = live?.kind === "ready" ? live.items : schedules;
  const scheduled = useMemo(() => live?.kind !== "failed" && !!nextFleetWakeup(rows), [live?.kind, rows]);
  const subscribe = useCallback((listener: () => void) => streams?.subscribe(workspaceId, fleetId, NO_TURNS, listener) ?? (() => {}), [streams, workspaceId, fleetId]);
  const snapshot = useCallback(() => {
    const value = streams?.getSnapshot(fleetId);
    return value?.connectionStatus === CONNECTION_STATUS.REVOKED ? null : labelFor(value?.fleet.pendingApprovals ?? initial, value?.turns.length ? value.latest : latestRun, scheduled);
  }, [streams, fleetId, initial, latestRun, scheduled]);
  const serverSnapshot = useCallback(() => labelFor(initial, latestRun, scheduled), [initial, latestRun, scheduled]);
  const label = useSyncExternalStore(subscribe, snapshot, serverSnapshot);
  if (!label) return null;
  return <span className={cn("hidden shrink-0 items-center gap-md text-eyebrow leading-eyebrow summary:inline-flex", label === "Scheduled" ? "text-muted-foreground" : label === "Needs a response" ? "text-attention" : "text-fleet-failure")}>
    <span className="size-1.5 rounded-full bg-current" aria-hidden="true" /><span className="sr-only summary:not-sr-only">{label}</span>
  </span>;
}

function labelFor(approvals: number, run: RunFigures | null | undefined, scheduled: boolean) {
  if (approvals > 0) return "Needs a response";
  if (run?.status === "fleet_error") return "Needs attention";
  return scheduled ? "Scheduled" : null;
}
