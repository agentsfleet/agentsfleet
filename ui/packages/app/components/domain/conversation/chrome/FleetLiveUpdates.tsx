"use client";

import { createContext, use, type ReactNode } from "react";

const Paused = createContext(false);

export function useFleetLiveUpdates(awaitingActivity: boolean, running = true) {
  if (!running) return "live";
  if (use(Paused)) return "paused";
  return awaitingActivity ? "restored" : "live";
}

export function FleetLiveUpdates({paused, children}: {paused: boolean; children: ReactNode}) {
  return <Paused value={paused}>{children}</Paused>;
}
