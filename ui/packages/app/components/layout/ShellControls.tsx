"use client";

import Link from "next/link";
import { SidebarSimpleIcon } from "@phosphor-icons/react/ssr";
import { CollapseIcon } from "./RailIcons";
import { BrandMark, Button, TooltipButton, cn } from "@agentsfleet/design-system";
import { workspacePath } from "@/lib/workspace-routes";
import { shellSidebarState } from "./shell-sidebar-state";

export function ShellControls({workspaceId, collapsed}: {workspaceId: string | null; collapsed: boolean}) {
  return <div data-testid="shell-leading-cluster" className="mb-1.5 flex h-11 md:h-12 shrink-0 items-center justify-center px-sm md:px-md">
    <Button asChild variant="ghost" className={cn("border-0 h-11 w-11 min-w-0 justify-center px-0 hover:bg-muted hover:text-foreground [&_svg]:size-11 md:[&_svg]:size-12 md:size-12", !collapsed && "md:w-full md:justify-start md:gap-md md:px-0")} aria-label="agentsfleet home">
      <Link href={workspaceId ? workspacePath(workspaceId, "fleets/new") : "/"} prefetch={false}>
        <span className="size-11 shrink-0 rounded-full bg-[#151716] shadow-[0_0_0_1px_var(--horizon-line)] md:size-12">
          <BrandMark viewBox="-4 -4 32 32" className="size-11 md:size-12" />
        </span>
        {!collapsed ? <span className="hidden text-base leading-5 font-[750] tracking-[-.04em] text-brand-wordmark md:inline">agentsfleet</span> : null}
      </Link>
    </Button>
  </div>;
}

export function SidebarExpandControl({collapsed}: {collapsed: boolean}) {
  const Icon = collapsed ? SidebarSimpleIcon : CollapseIcon;
  const label = collapsed ? "Expand navigation" : "Collapse navigation";
  return <TooltipButton type="button" variant="ghost" tooltip={collapsed ? label : null} aria-label={label}
    aria-expanded={!collapsed} aria-controls="app-sidebar-nav" onClick={shellSidebarState.toggle}
    className={cn("rail-action hidden h-12 min-h-12 w-full items-center gap-lg md:inline-flex hover:bg-muted hover:text-foreground [&_svg]:size-5", collapsed ? "justify-center px-0" : "justify-start px-md")}>
    <Icon size={20} className="size-5" aria-hidden="true" />{collapsed ? null : label}
  </TooltipButton>;
}
