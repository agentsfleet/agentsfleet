"use client";

import { type Button, cn, TooltipButton } from "@agentsfleet/design-system";
import type { ComponentProps } from "react";
import { accountName, nameInitials } from "@/lib/auth/account-name";
import { useCurrentUser } from "@/lib/auth/client";
import { AccountAvatar } from "@/components/account/AccountAvatar";

type WorkspaceSwitcherTriggerProps = Omit<ComponentProps<typeof Button>, "children" | "size" | "variant"> & {
  activeLabel: string;
  busy?: boolean;
  failed?: boolean;
  collapsed?: boolean;
};

export function WorkspaceSwitcherTrigger({ activeLabel, busy = false, failed = false, collapsed = false, "aria-label": menuLabel = "Workspace and account menu", ...props }: WorkspaceSwitcherTriggerProps) {
  const { userId, displayName, emailAddress, imageUrl } = useCurrentUser();
  const name = accountName(displayName, emailAddress);
  const initials = nameInitials(name);
  const displayLabel = name || "Your workspace";
  const subtitle = failed ? "Retry account menu" : activeLabel;
  const visibleLabel = [!busy && initials, !collapsed && displayLabel, !collapsed && subtitle].filter(Boolean).join(" ");
  // The visible text stays contiguous in the name, and the active workspace
  // always ends it: a collapsed trigger shows only initials but still says where you are.
  const accessibleLabel = [menuLabel, emailAddress, visibleLabel, collapsed && !busy && subtitle].filter(Boolean).join(": ");
  return <TooltipButton tooltip={emailAddress || displayLabel} type="button" variant="ghost" size="lg" aria-label={accessibleLabel}
    className={cn("group h-11 min-h-11 w-full min-w-0 justify-center gap-2.5 px-0 py-sm hover:bg-muted hover:text-foreground max-md:focus-visible:ring-offset-2 md:h-10 md:min-h-10 md:gap-lg md:border-0", !collapsed && "md:justify-start md:px-md")}
    {...props}>
    <AccountAvatar userId={userId} name={name} imageUrl={imageUrl} busy={busy} />{" "}
    {!collapsed ? <>
      <span className="hidden min-w-0 flex-1 flex-col items-start md:flex">
        <span className="w-full truncate text-left text-label font-medium leading-label text-muted-foreground" title={name}>{displayLabel}</span>{" "}
        <span className="sr-only" title={activeLabel}>{subtitle}</span>
      </span>

    </> : null}
  </TooltipButton>;
}
