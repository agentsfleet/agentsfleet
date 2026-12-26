"use client";

import Link from "next/link";
import { workspaceIdFromPath, workspacePath } from "@/lib/workspace-routes";
import { usePathname } from "next/navigation";
import { CpuIcon, UsersIcon, ChartBarIcon, ShieldIcon } from "@phosphor-icons/react/ssr";
import { PageHeader, TooltipButton } from "@agentsfleet/design-system";
import { NewFleetIcon } from "./RailIcons";
import { PRIMARY_NAV, WORKSPACE_NAV } from "./sidebar-navigation-data";

const ACCOUNT_PAGES = [
  {path: "settings/models", label: "Models", icon: CpuIcon},
  {path: "settings/members", label: "Team", icon: UsersIcon},
  {path: "settings/billing", label: "Usage", icon: ChartBarIcon},
  {path: "settings/security", label: "Security", icon: ShieldIcon},
] as const;

/** Display only: routing, authorization and account selection keep their owners. */
export function ResourceHeader({workspaceId: selectedWorkspace = null}: {workspaceId?: string | null}) {
  const pathname = usePathname();
  const workspaceId = workspaceIdFromPath(pathname) ?? selectedWorkspace;
  const page = [...PRIMARY_NAV, ...WORKSPACE_NAV, ...ACCOUNT_PAGES].find(entry => {
    const suffix = entry.path.startsWith("/") ? entry.path : `/${entry.path}`;
    return pathname === suffix || pathname.endsWith(suffix);
  });
  if (!page) return null;
  const Icon = page.icon;
  return <PageHeader data-resource-header={page.path} className="h-16 shrink-0 flex-row items-center gap-lg border-b border-border-subtle px-lg summary-medium:px-xl summary-wide:px-2xl" actions={<div className="flex items-center gap-lg">
    {page.path !== "fleets/new" && <HeaderConstellation />}
    {workspaceId && <NewFleetShortcut workspaceId={workspaceId} />}
  </div>}>
    <span className="flex items-center gap-md text-label summary-medium:gap-lg font-semibold"><Icon data-app-header-icon="" size={20} className="hidden text-(--aurora) summary:block" aria-hidden="true" /><span data-app-header-title="">{page.label}</span></span>
  </PageHeader>;
}

/** One navigation intent for account, resource and conversation headers. */
export function NewFleetShortcut({workspaceId}: {workspaceId: string}) {
  return <TooltipButton tooltip="New fleet" asChild variant="ghost" size="icon-header" aria-label="New fleet"><Link href={workspacePath(workspaceId, "fleets/new")}><NewFleetIcon size={16} className="text-foreground" aria-hidden="true" /></Link></TooltipButton>;
}

function HeaderConstellation() {
  return <svg className="star-map mr-lg self-center text-(--aurora)" aria-hidden="true" width="148" height="44" viewBox="0 0 148 44" fill="currentColor">
    <path d="M4 29 30 21 61 32 81 15 112 22 144 7" fill="none" stroke="currentColor" strokeOpacity=".36" pathLength="1" strokeDasharray="1" />
    <circle cx="4" cy="29" r="1.5" /><circle cx="30" cy="21" r="2" /><circle cx="61" cy="32" r="1.5" />
    <circle cx="81" cy="15" r="2.5" /><circle cx="112" cy="22" r="1.5" /><circle cx="144" cy="7" r="2" />
    <g opacity=".36"><circle cx="14" cy="8" r="1" /><circle cx="44" cy="11" r="1" /><circle cx="91" cy="37" r="1" /><circle cx="129" cy="29" r="1" /></g>
  </svg>;
}
