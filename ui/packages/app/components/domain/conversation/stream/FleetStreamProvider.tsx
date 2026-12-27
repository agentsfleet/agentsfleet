"use client";

import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import { FleetStreams } from "@/lib/streaming/fleet-stream-registry";

const StreamContext = createContext<FleetStreams | null>(null);

/** The caller keys this owner by account, workspace and signed-in subject. */
export function FleetStreamProvider({children, streams: supplied, live = true}: {children: ReactNode; streams?: FleetStreams; live?: boolean}) {
  const [streams] = useState(() => supplied ?? new FleetStreams({live}));
  useEffect(() => () => streams.close(), [streams]);
  return <StreamContext value={streams}>{children}</StreamContext>;
}

export function useFleetStreams(): FleetStreams {
  const streams = useContext(StreamContext);
  if (!streams) throw new Error("Fleet chat requires an identity-owned stream provider.");
  return streams;
}

/** Presentation can keep its server-rendered value outside a live fleet. */
export function useOptionalFleetStreams(): FleetStreams | null {
  return useContext(StreamContext);
}
