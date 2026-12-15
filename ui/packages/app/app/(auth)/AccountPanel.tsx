"use client";

import { useState, type ReactNode } from "react";
import { ArrowClockwiseIcon } from "@phosphor-icons/react/ssr";
import { Button, PageTitle, WatchSky } from "@agentsfleet/design-system";

type Props = { arrival: "first" | "return"; title: string; description: string; children: ReactNode };

export function AccountPanel({ arrival, title, description, children }: Props) {
  const [flight, setFlight] = useState(0);
  return (
    <div className="guffy-account" data-arrival={arrival}>
      <div className="guffy-hello">
        <WatchSky key={flight} variant="account" />
        <PageTitle>{title}</PageTitle>
        <p>{description}</p>
        <Button variant="ghost" size="compact" className="flight-replay" onClick={() => setFlight(value => value + 1)}>
          <ArrowClockwiseIcon size={16} aria-hidden="true" />Replay flight
        </Button>
      </div>
      <div className="guffy-form">{children}</div>
    </div>
  );
}
