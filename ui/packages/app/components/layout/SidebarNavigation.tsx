"use client";

import { AiSetup } from "@/components/ai-apps/AiSetup";
import dynamic from "next/dynamic";
import { usePathname } from "next/navigation";
import { cn, Nav, TooltipProvider } from "@agentsfleet/design-system";
import type { TenantWorkspace } from "@/lib/api/workspaces";
import { workspaceIdFromPath } from "@/lib/workspace-routes";
import { useDesktopNavigationViewport, useShellSidebar } from "./shell-sidebar-state";
import { NavSection } from "./SidebarNavigationSections";
import { PRIMARY_NAV, resolveActiveHref, resolveHref } from "./sidebar-navigation-data";

import { Suspense, useEffect } from "react";
import { setAnalyticsContext } from "@/lib/analytics/posthog";
import { CollapsedFleetListTrigger, SidebarFleets } from "./SidebarFleets";
import WorkspaceSwitcher from "./WorkspaceSwitcher";
import { ShellBalance, type ShellBilling } from "./BalanceLink";
import { ShellControls } from "./ShellControls";
import { useCurrentUser } from "@/lib/auth/client";
import { FleetSelectionProvider } from "./FleetSelection";
import { MobileNavigation } from "./MobileNavigation";

const WorkspaceSearch = dynamic(() => import("./WorkspaceSearch").then(module => module.WorkspaceSearch));

export { resolveActiveHref } from "./sidebar-navigation-data";

type SidebarNavigationProps = {
  workspaces?: TenantWorkspace[];
  billing?: ShellBilling;
  pathname: string;
  workspaceId: string | null;

  collapsed: boolean;
  onNavigate: () => void;
};

export function DesktopSidebarNavigation({
  workspaces,
  billing,
}: {
  workspaces: TenantWorkspace[];
  billing?: ShellBilling;

}) {
  const pathname = usePathname();
  const { isLoaded } = useCurrentUser();
  const {collapsed, width} = useShellSidebar();
  const workspaceId =
    workspaceIdFromPath(pathname) ?? workspaces[0]?.id ?? null;
  useEffect(() => {
    if (isLoaded === false) return;
    setAnalyticsContext({workspaceId, workspaceCount: workspaces.length});
  }, [workspaceId, workspaces.length, isLoaded]);
  return (
    <div
      className={cn(
        "h-full shrink-0 transition-all duration-snap ease-snap",
        width,
      )}
    >
      <SidebarNavigation
        workspaces={workspaces}
        billing={billing}
        pathname={pathname}
        workspaceId={workspaceId}
        collapsed={collapsed}
        onNavigate={() => {}}
      />
    </div>
  );
}

export function SidebarNavigation({ pathname, workspaceId, collapsed, onNavigate, workspaces = [], billing }: SidebarNavigationProps) {
  const desktop = useDesktopNavigationViewport();
  const {userId} = useCurrentUser();
  const account = workspaces.find(item => item.id === workspaceId)?.account.tenant_id ?? null;
  const entries = PRIMARY_NAV;
  const activeHref = resolveActiveHref(entries.map((entry) => resolveHref(entry, workspaceId)), pathname);
  const shared = { activeHref, workspaceId, onNavigate, collapsed };
  return <TooltipProvider><Nav aria-label="Primary" className="flex h-full min-h-0 flex-col gap-[5px] overflow-y-auto py-lg">
    <ShellControls workspaceId={workspaceId} collapsed={collapsed} />
    <div className="shrink-0"><NavSection items={entries} {...shared} /></div>
    <FleetSelectionProvider key={`${account}:${workspaceId}:${userId}`}>
      {workspaceId && userId && account && <Suspense fallback={<div aria-hidden="true" className="min-h-11" />}>
        <WorkspaceSearch workspace={workspaceId} collapsed={collapsed} />
      </Suspense>}
      {!collapsed && desktop ? <div className="mt-[7px] hidden min-h-[84px] flex-1 overflow-y-auto md:block">
        <Suspense><SidebarFleets account={account} workspace={workspaceId} onNavigate={onNavigate} /></Suspense>
      </div> : <div className="flex flex-1 flex-col">{collapsed && desktop && workspaceId ? <CollapsedFleetListTrigger /> : null}</div>}
      <div className="flex shrink-0 flex-col gap-[3px] border-t border-[var(--horizon-line)] px-sm pt-2.5 md:px-md">
        <AiSetup collapsed={collapsed} />
        <MobileNavigation pathname={pathname} workspaceId={workspaceId} account={account} />
      </div>
    </FleetSelectionProvider>
    <div className="flex shrink-0 items-center gap-xs px-sm md:px-md">
      <div className="min-w-0 flex-1"><WorkspaceSwitcher workspaces={workspaces} collapsed={collapsed} billing={billing} /></div>
      {!collapsed && billing && <Suspense fallback={null}><ShellBalance billing={billing} /></Suspense>}
    </div>
  </Nav></TooltipProvider>;
}
