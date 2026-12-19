"use client";

import Link from "next/link";
import { CollapseIcon } from "./RailIcons";
import { BrandMark, Button, TooltipButton, cn } from "@agentsfleet/design-system";
import { workspacePath } from "@/lib/workspace-routes";
import { shellSidebarState } from "./shell-sidebar-state";

export function ShellControls({workspaceId, collapsed}: {workspaceId: string | null; collapsed: boolean}) {
  return <div data-testid="shell-leading-cluster" className={cn("mb-1.5 flex min-h-11 shrink-0 items-center justify-center gap-0.5 px-sm md:min-h-12 md:px-md", collapsed ? "flex-col" : "md:pb-1.5")}>
    <Button asChild variant="ghost" className={cn("border-0 size-11 min-w-0 justify-center px-0 hover:bg-muted hover:text-foreground [&_svg]:size-10 md:size-10", !collapsed && "md:flex-1 md:justify-start md:gap-md md:px-0")} aria-label="agentsfleet home">
      <Link href={workspaceId ? workspacePath(workspaceId, "fleets/new") : "/"} prefetch={false}>
        <BrandMark viewBox="-4 -4 32 32" className="size-10" />
        {!collapsed ? <span className="hidden text-[15px] leading-5 font-[750] tracking-[-.04em] text-brand-wordmark md:inline">agentsfleet</span> : null}
      </Link>
    </Button>
    <SidebarExpandControl collapsed={collapsed} />
  </div>;
}

function SidebarExpandControl({collapsed}: {collapsed: boolean}) {
  const label = collapsed ? "Expand navigation" : "Collapse navigation";
  return <TooltipButton type="button" variant="ghost" tooltip={label} aria-label={label}
    aria-expanded={!collapsed} aria-controls="app-sidebar-nav" onClick={shellSidebarState.toggle}
    className="rail-action hidden size-10 shrink-0 items-center justify-center px-0 md:inline-flex hover:bg-muted hover:text-foreground [&_svg]:size-5">
    <CollapseIcon size={20} className={cn("size-5", collapsed && "-scale-x-100")} aria-hidden="true" />
  </TooltipButton>;
}
