"use client";

import dynamic from "next/dynamic";
import { TooltipButton } from "@agentsfleet/design-system";
import { FleetLayersIcon } from "@/components/layout/RailIcons";
import { useCurrentUser } from "@/lib/auth/client";
import { shellSidebarState } from "./shell-sidebar-state";

const RecentFleetList = dynamic(() => import("./RecentFleetList").then(module => module.RecentFleetList));
export function SidebarFleets({account, workspace, onNavigate, overlay = false}: {account: string | null; workspace: string | null; onNavigate: () => void; overlay?: boolean}) {
  const {userId} = useCurrentUser();
  if (!workspace || !userId || !account) return null;
  return <div key={`${account}:${workspace}:${userId}`} className={overlay ? "ph-no-capture ph-no-record px-sm" : "ph-no-capture ph-no-record px-sm md:px-md"}>
    <RecentFleetList workspace={workspace} onNavigate={onNavigate} />
  </div>;
}

export function CollapsedFleetListTrigger() {
  return <TooltipButton variant="ghost" tooltip="Your Fleets" aria-label="Your Fleets" onClick={shellSidebarState.toggle}
    className="mx-auto hidden size-12 px-0 hover:bg-muted hover:text-foreground md:inline-flex [&_svg]:size-5"><FleetLayersIcon size={20} aria-hidden="true" /></TooltipButton>;
}
