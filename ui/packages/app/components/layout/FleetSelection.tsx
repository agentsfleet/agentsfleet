"use client";

import type { NativeFleetSummary } from "@/lib/api/fleet-detail";
import type { ReactNode } from "react";
import { createContext, useState } from "react";
import { useRecentPageOwner } from "@/lib/api/recent-page-owner";
import { Time } from "@agentsfleet/design-system";

type FleetPick = {fleet: NativeFleetSummary; revision: number; clear: () => void};

// Search keeps its own cursor. Only navigation shares retained pages.
export const NavigationPages = createContext<ReturnType<typeof useRecentPageOwner<NativeFleetSummary>> | null>(null);
export const FleetSelection = createContext<FleetPick | null>(null);
export const PickFleet = createContext<((fleet: NativeFleetSummary) => void) | null>(null);

export function FleetSelectionProvider({children}: {children: ReactNode}) {
  const pages = useRecentPageOwner<NativeFleetSummary>();
  const [selection, setSelection] = useState<FleetPick | null>(null);
  function reveal(fleet: NativeFleetSummary) {
    setSelection(previous => ({fleet, revision: (previous?.revision ?? 0) + 1, clear: () => setSelection(null)}));
  }
  return <NavigationPages value={pages}>
    <PickFleet value={reveal}><FleetSelection value={selection}>{children}</FleetSelection></PickFleet>
  </NavigationPages>;
}

export function ArchivedDate({fleet, search = false}: {fleet: NativeFleetSummary; search?: boolean}) {
  return <span className="shrink-0 whitespace-nowrap text-eyebrow font-medium text-text-dim">
    <span className={search ? undefined : "sr-only"}>Archived · </span><span className="sr-only">Last updated </span>
    <Time value={fleet.updated_at} format="date" tooltip={false} />
  </span>;
}
