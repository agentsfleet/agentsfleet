"use client";

import { useEffect, useState } from "react";
import { WakePulse, cn } from "@agentsfleet/design-system";
import { CONNECTION_STATUS, type ConnectionStatus } from "../stream/useFleetTurnStream";

const CONNECTING_DELAY_MS = 300;
const ARRIVAL_CUE_MS = 700;

/** A fast stream opens silently. Only a visible wait needs a "Live" confirmation. */
export function FleetConnectionIndicator({status}: {status: ConnectionStatus}) {
  const [visible, setVisible] = useState(false);
  useEffect(() => {
    if (status === CONNECTION_STATUS.CONNECTING) {
      if (visible) return;
      const delay = setTimeout(() => setVisible(true), CONNECTING_DELAY_MS);
      return () => clearTimeout(delay);
    }
    if (status === CONNECTION_STATUS.LIVE) {
      if (!visible) return;
      const timer = setTimeout(() => setVisible(false), ARRIVAL_CUE_MS);
      return () => clearTimeout(timer);
    }
    // Recovery is already visible beside the composer. Confirm it on arrival.
    setVisible(status === CONNECTION_STATUS.RECONNECTING);
  }, [status, visible]);

  const live = status === CONNECTION_STATUS.LIVE;
  if (!visible || (!live && status !== CONNECTION_STATUS.CONNECTING)) return null;
  const label = live ? "Live" : "Connecting…";
  return <output data-testid="fleet-chat-header"
    className="pointer-events-none absolute left-lg top-sm z-20 flex min-w-28 justify-center rounded-md border border-border bg-background px-sm py-xs shadow-sm">
    <span aria-label={`Connection status: ${label}`}
      className={cn("inline-flex items-center gap-sm font-sans text-label motion-safe:animate-in motion-safe:fade-in-0 motion-safe:duration-stream",
        live ? "text-pulse" : "text-info")}
      data-connection={status} data-arrived={live || undefined}>
      <WakePulse live={live} aria-hidden="true"
        className={cn("inline-block h-2 w-2 rounded-full bg-current", !live && "motion-safe:animate-pulse")} />
      <span data-chat-loading={!live}>{label}</span>
    </span>
  </output>;
}
