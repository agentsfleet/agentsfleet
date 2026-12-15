import type { ReactNode } from "react";
import { DashboardPanel } from "@agentsfleet/design-system";
import { FleetConnectionIndicator } from "../chrome/FleetConnectionIndicator";
import type { ConnectionStatus } from "../stream/useFleetTurnStream";

export function FleetThreadPanel({status, children}: {status: ConnectionStatus; children: ReactNode}) {
  return <DashboardPanel data-fleet-chat-transcript="" padding="none"
    className="page-entrance relative flex min-h-0 flex-1 flex-col overflow-clip rounded-none border-0 bg-background">
    <FleetConnectionIndicator status={status} />
    {children}
  </DashboardPanel>;
}
