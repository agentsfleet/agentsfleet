"use client";

import { useEffect, useRef } from "react";
import { useCurrentUser } from "@/lib/auth/client";
import { captureProductEvent } from "@/lib/analytics/posthog";
import { EVENTS } from "@/lib/analytics/events";

// Fires fleet_viewed once per fleet the operator opens after Clerk hydrates.
// Waiting for `isLoaded !== false` prevents mount-time capture from being
// discarded by `AnalyticsIdentityGate` on hard page loads.
export function FleetViewedTracker({ fleetId, status }: { fleetId: string; status: string }) {
  const { isLoaded } = useCurrentUser();
  const statusRef = useRef(status);
  statusRef.current = status;
  const reportedRef = useRef<string | null>(null);
  useEffect(() => {
    if (isLoaded === false || reportedRef.current === fleetId) return;
    reportedRef.current = fleetId;
    captureProductEvent(EVENTS.fleet_viewed, { fleet_id: fleetId, status: statusRef.current });
  }, [fleetId, isLoaded]);
  return null;
}
