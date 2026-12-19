"use client";

import type { NativeFleetSummary } from "@/lib/api/fleet-detail";
import type { ReactNode } from "react";
import { createContext, useState } from "react";
import { Time } from "@agentsfleet/design-system";

type FleetPick = {fleet: NativeFleetSummary; revision: number; clear: () => void};

// Search, the drawer and a remounted sidebar start with independent page
// cursors. Keep only the chosen row in the identity-scoped shell.
export const FleetSelection = createContext<FleetPick | null>(null);
export const PickFleet = createContext<((fleet: NativeFleetSummary) => void) | null>(null);

export function FleetSelectionProvider({children}: {children: ReactNode}) {
  const [selection, setSelection] = useState<FleetPick | null>(null);
  function reveal(fleet: NativeFleetSummary) {
    setSelection(previous => ({fleet, revision: (previous?.revision ?? 0) + 1, clear: () => setSelection(null)}));
  }
  return <PickFleet value={reveal}><FleetSelection value={selection}>{children}</FleetSelection></PickFleet>;
}

export function ArchivedDate({fleet, search = false}: {fleet: NativeFleetSummary; search?: boolean}) {
  return <span className="shrink-0 whitespace-nowrap text-eyebrow font-medium text-text-dim">
    <span className={search ? undefined : "sr-only"}>Archived · </span><span className="sr-only">Last updated </span>
    <Time value={fleet.updated_at} format="date" />
  </span>;
}
