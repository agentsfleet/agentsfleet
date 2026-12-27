import type { ThreadPage } from "@/lib/api/turns";
import { useEffect, useMemo, useState } from "react";
import { AppRouterContext } from "next/dist/shared/lib/app-router-context.shared-runtime";
import { PathnameContext, SearchParamsContext } from "next/dist/shared/lib/hooks-client-context.shared-runtime";
import { PageLayout, TooltipProvider } from "@agentsfleet/design-system";
import { ShellFrame } from "@/components/layout/ShellFrame";
import { RouteLoading } from "@/components/layout/RouteLoading";
import NewFleetChat from "@/components/domain/fleet/NewFleetChatDynamic";
import { FleetWorkspace } from "@/components/domain/fleet/FleetWorkspace";
import { FleetListSections } from "@/components/domain/fleet/FleetListSections";
import { FleetNetworkSection } from "@/components/domain/network/FleetNetworkSection";
import { ChatView } from "@/app/(dashboard)/w/[workspaceId]/fleets/[id]/components/ChatView";
import { FleetHeader } from "@/app/(dashboard)/w/[workspaceId]/fleets/[id]/components/FleetHeader";
import { FleetDetailSchema } from "@/lib/api/fleet-detail";
import { buildRunSummary } from "@/lib/turns/run-summary";
import { OWN_ACCOUNT } from "@/tests/helpers/workspace-fixtures";
import { FLEET_DETAIL, FLEET_ID, MODEL, WORKSPACE } from "@/tests/helpers/fleet-fixtures";
import { RESEARCH } from "./web-research-data";
import { NEW_FLEET } from "./new-fleet-data";

const OTHER_WORKSPACE = "0199a801-1000-7000-8000-000000000099";
const NEW_PATH = `/w/${WORKSPACE}/fleets/new`;
const FLEET_PATH = /^\/w\/([^/]+)\/fleets\/([^/]+)$/;
const VIEWER = "fixture-owner";
const WORKSPACES = [
  {id: WORKSPACE, name: "Release workspace", created_at: "2026-01-01T00:00:00Z", ...OWN_ACCOUNT},
  {id: OTHER_WORKSPACE, name: "Engineering workspace", created_at: "2026-01-01T00:00:00Z", ...OWN_ACCOUNT},
];

/**
 * New fleet and the fleet page it opens, as the app composes them, under a
 * router that moves the address bar the way Next's does. Only the API is the
 * probe server's: a create makes the scenario's fleet, and its thread read
 * answers that fleet's first message.
 */
export function NewFleetFixture({research = false}: {research?: boolean}) {
  const query = new URLSearchParams(location.search);
  const restore = query.has("restoreChat");
  const multiWorkspace = query.has("multiWorkspace");
  const existing = FLEET_PATH.test(location.pathname) ? location.pathname : `/w/${WORKSPACE}/fleets/${FLEET_ID}`;
  const [path, setPath] = useState(research || restore ? existing : NEW_PATH);
  const router = useMemo(() => {
    const go = (href: string) => {history.replaceState(null, "", `${href}${location.search}`); setPath(href);};
    const replace = (href: string) => {
      if (!new URLSearchParams(location.search).has("hold-fleet-navigation")) {go(href); return;}
      document.documentElement.dataset.pendingFleetNavigation = "true";
      window.addEventListener("commit-fleet-navigation", () => go(href), {once: true});
    };
    return {bfcacheId: "new-fleet", back() {}, forward() {}, refresh() {}, push: go, replace, async prefetch() {}};
  }, []);
  const match = FLEET_PATH.exec(path);
  const activeWorkspace = match?.[1] ?? WORKSPACE;
  const fleet = match?.[2];
  const visibleWorkspaces = multiWorkspace ? WORKSPACES : WORKSPACES.slice(0, 1);
  return <AppRouterContext value={router}><PathnameContext value={path}><SearchParamsContext value={new URLSearchParams()}>
    <TooltipProvider><ShellFrame workspaces={visibleWorkspaces}>
      {fleet && fleet !== "new" ? <FleetRoute key={fleet} fleetId={fleet} research={research} restore={restore} />
        : <PageLayout fullHeight className="flex min-h-0 flex-1 flex-col"><NewFleetChat account="fixture-account" workspace={activeWorkspace} /></PageLayout>}
    </ShellFrame></TooltipProvider>
  </SearchParamsContext></PathnameContext></AppRouterContext>;
}

/** The fleet page: its thread read first, as the server renders it, then the live chat over it. */
function FleetRoute({fleetId, research, restore}: {fleetId: string; research: boolean; restore: boolean}) {
  const [page, setPage] = useState<ThreadPage | null>(null);
  useEffect(() => {
    const owner = new AbortController();
    void fetch(`/live/v1/workspaces/${WORKSPACE}/fleets/${fleetId}/messages?limit=20`, {signal: owner.signal})
      .then(response => response.json()).then((value: ThreadPage) => setPage(value)).catch(() => undefined);
    return () => owner.abort();
  }, [fleetId]);
  if (!page) return <RouteLoading label="Loading fleet" />;
  const fleet = {...FleetDetailSchema.parse({...FLEET_DETAIL, id: fleetId, name: new URLSearchParams(location.search).get("acceptanceFleet") ?? (restore ? "Restore and verify" : research ? RESEARCH.name : NEW_FLEET.name), ...(research ? {http_egress: "public"} : {}), pending_approvals: 0}), schedules: []};
  return <div data-fleet-workspace className="flex h-full min-h-0 flex-1 flex-col overflow-clip">
    <FleetWorkspace account={OWN_ACCOUNT.account.tenant_id} workspace={WORKSPACE} fleet={fleet} models={[MODEL]} viewer={VIEWER}>
      <FleetHeader workspaceId={WORKSPACE} fleet={fleet} canGrant />
      <div className="page-entrance flex h-full min-h-0 min-w-0 flex-1 flex-col overflow-clip">
        <ChatView workspaceId={WORKSPACE} fleetId={fleetId} schedules={fleet.schedules} senderLabel={fleet.name} modelLabel={MODEL.label}
          lists={<FleetListSections><FleetNetworkSection /></FleetListSections>} initial={page.items}
          initialSummary={buildRunSummary(fleet.status, page, fleet.pending_approvals)}
          approvalsHref={`/w/${WORKSPACE}/fleets/${fleetId}#fleet-approvals`} viewer={VIEWER} senderNames={[]} />
      </div>
    </FleetWorkspace>
  </div>;
}
