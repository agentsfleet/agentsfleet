"use client";

import { useState, type ReactNode } from "react";
import { WatchSky } from "@agentsfleet/design-system";

// The server renders the heading and replay button. Only the scene remounts.
export function AccountFlight({ children }: { children: ReactNode }) {
  const [flight, setFlight] = useState(0);
  return (
    <form className="guffy-hello" action={() => setFlight(value => value + 1)}>
      <WatchSky key={flight} variant="account" />
      {children}
    </form>
  );
}
