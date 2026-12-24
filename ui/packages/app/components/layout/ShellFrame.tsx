import { Suspense } from "react";
import type { WaitingInvite } from "@/lib/api/invites";
import type { TenantWorkspace } from "@/lib/api/workspaces";
import type { ShellBilling } from "./BalanceLink";
import { RouteLoading } from "./RouteLoading";
import { InviteNotice } from "./InviteNotice";
import {
  DesktopSidebarNavigation,
} from "./SidebarNavigation";
import { WorkspaceCreationProvider } from "./WorkspaceCreationProvider";
import { ResourceHeader } from "./ResourceHeader";
import { FleetNoticeProvider } from "./FleetNoticeProvider";

const SIDEBAR_NAV_ID = "app-sidebar-nav";

type ShellFrameProps = {
  children: React.ReactNode;
  workspaces?: TenantWorkspace[];

  /** Null when the read failed or there is no session: the header says nothing. */
  billing?: ShellBilling;
  /** Invites waiting for the signed-in person; empty hides the notice. */
  waitingInvites?: readonly WaitingInvite[] | Promise<readonly WaitingInvite[]>;
};

export function ShellFrame({
  children,
  workspaces = [],

  billing = null,
  waitingInvites = [],
}: ShellFrameProps) {
  const knownWorkspaceIds = workspaces.map((workspace) => workspace.id);
  return (
    <WorkspaceCreationProvider knownWorkspaceIds={knownWorkspaceIds}>
      <FleetNoticeProvider><div
        className="app-surface app-shell fixed inset-0 grid h-dvh grid-cols-[auto_minmax(0,1fr)] bg-surface-deep pb-sm pr-sm summary:pb-md summary:pr-md"
        data-surface="dashboard"
      >
        <aside
          id={SIDEBAR_NAV_ID}
          className="app-sidebar flex min-h-0 flex-col overflow-hidden"
        >
          <DesktopSidebarNavigation
            workspaces={workspaces}
            billing={billing}
          />
        </aside>

        <main className="app-dashboard-canvas min-h-0 min-w-0 overflow-y-auto rounded-lg border border-border-subtle bg-background has-[[data-fleet-chat-transcript]]:[--app-canvas-block:0px] has-[[data-fleet-chat-transcript]]:overflow-hidden md:has-[[data-page-layout]]:overflow-hidden">
          <ResourceHeader workspaceId={workspaces[0]?.id ?? null} />
          <div className="flex min-h-full w-full flex-col has-[[data-fleet-chat-transcript]]:h-full has-[[data-fleet-chat-transcript]]:min-h-0 md:has-[[data-page-layout]]:h-full md:has-[[data-page-layout]]:min-h-0">
            <Suspense fallback={null}><InviteNotice waiting={waitingInvites} /></Suspense>
            {children}
            {/* Next can briefly remove the outgoing route before its loader
                mounts. CSS fills that empty slot in the same paint. */}
            <div data-testid="shell-route-loading" className="shell-route-loading hidden only:flex flex-1">
              <RouteLoading />
            </div>
          </div>
        </main>
      </div></FleetNoticeProvider>
    </WorkspaceCreationProvider>
  );
}
