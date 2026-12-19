"use client";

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
import type { TenantBilling } from "@/lib/types";
import { BalanceLink } from "./BalanceLink";
import { ShellControls, SidebarExpandControl } from "./ShellControls";
import { useCurrentUser } from "@/lib/auth/client";
import { MobileNavigation } from "./MobileNavigation";

const WorkspaceSearch = dynamic(() => import("./WorkspaceSearch").then(module => module.WorkspaceSearch));

export { resolveActiveHref } from "./sidebar-navigation-data";

type SidebarNavigationProps = {
  workspaces?: TenantWorkspace[];
  billing?: TenantBilling | null;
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
  billing?: TenantBilling | null;

}) {
  const pathname = usePathname();
  const {collapsed, width} = useShellSidebar();
  const workspaceId =
    workspaceIdFromPath(pathname) ?? workspaces[0]?.id ?? null;
  useEffect(() => {
    setAnalyticsContext({workspaceId, workspaceCount: workspaces.length});
  }, [workspaceId, workspaces.length]);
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
    <div className="shrink-0"><NavSection items={entries.slice(0,1)} {...shared} /></div>
    {workspaceId && userId && account && <Suspense fallback={<div aria-hidden="true" className="min-h-11" />}>
      <WorkspaceSearch key={`${account}:${workspaceId}:${userId}`} workspace={workspaceId} collapsed={collapsed} />
    </Suspense>}
    {!collapsed && desktop ? <div className="mt-[7px] hidden min-h-[84px] flex-1 overflow-y-auto md:block">
      <Suspense><SidebarFleets account={account} workspace={workspaceId} onNavigate={onNavigate} /></Suspense>
    </div> : <div className="flex flex-1 flex-col">{collapsed && desktop && workspaceId ? <CollapsedFleetListTrigger /> : null}</div>}
    <div className="shrink-0 border-t border-[var(--horizon-line)] pt-2.5"><NavSection items={entries.slice(1)} {...shared} /></div>
    <div className="flex shrink-0 flex-col gap-[3px] px-sm md:px-md">
      {!collapsed && billing ? <div className="mt-0.5 mb-1.5 hidden md:block"><BalanceLink balanceNanos={billing.balance_nanos} isExhausted={billing.is_exhausted} /></div> : null}
      <div className="hidden md:block"><SidebarExpandControl collapsed={collapsed} /></div>
      <MobileNavigation pathname={pathname} workspaceId={workspaceId} account={account} />
      <WorkspaceSwitcher workspaces={workspaces} collapsed={collapsed} billing={billing} />
    </div>
  </Nav></TooltipProvider>;
}
