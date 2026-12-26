"use client";

import { useEffect, useState } from "react";
import { Spinner } from "@agentsfleet/design-system";
import { CONNECTION_STATUS, type ConnectionStatus } from "../stream/useFleetTurnStream";

// not a limit: it only delays a label
const CONNECTING_DELAY_MS = 300;

/** A slow, empty chat has one centered wait state. Arrival clears it silently. */
export function FleetConnectionIndicator({status}: {status: ConnectionStatus}) {
  const [visible, setVisible] = useState(false);
  useEffect(() => {
    if (status !== CONNECTION_STATUS.CONNECTING) {
      setVisible(false);
      return;
    }
    const delay = setTimeout(() => setVisible(true), CONNECTING_DELAY_MS);
    return () => clearTimeout(delay);
  }, [status]);

  if (!visible || status !== CONNECTION_STATUS.CONNECTING) return null;
  return <Spinner size="sm" label="Loading conversation…" data-testid="fleet-chat-header"
    className="m-auto text-label text-muted-foreground" />;
}
