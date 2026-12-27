import { claims, requireCredential } from "@/lib/auth/credential";
import { expandScopes, SCOPE } from "@/lib/auth/scopes";
import { notFound, redirect } from "next/navigation";
import { workspacePath } from "@/lib/workspace-routes";
import { ApiError } from "@/lib/api/errors";
import { getFleet, listFleetSchedules } from "@/lib/api/fleets";
import { runtimeModelLabel, type WorkspaceModel } from "@/lib/api/workspace-models";
import { dashboardWorkspaces } from "@/lib/auth/workspace-refusal";
import { RejectedSession } from "@/components/layout/RejectedSession";
import { FleetWorkspace } from "@/components/domain/fleet/FleetWorkspace";
import FleetListSectionsDynamic from "@/components/domain/fleet/FleetListSectionsDynamic";
import FleetNetworkSectionDynamic from "@/components/domain/network/FleetNetworkSectionDynamic";
import { getTenantBillingCached } from "@/lib/api/tenant_billing";
import { startChatData, type ChatViewData } from "./components/view-data";
import { ChatView } from "./components/ChatView";
import { FleetHeader } from "./components/FleetHeader";
import { buildRunSummary } from "@/lib/turns/run-summary";
import { FleetViewedTracker } from "./components/FleetViewedTracker";
import { namedMembers } from "@/lib/turns/sender-names";
import { AGENTSFLEET_STATUS } from "@/lib/api/fleets-types";
import type { FleetDetail } from "@/lib/types";
import type { FleetListSeed } from "@/components/domain/fleet/FleetListsProvider";
import type { FleetSettingsValue } from "@/components/domain/fleet/FleetSettings";

export const dynamic = "force-dynamic";

export default async function FleetDetailPage({
  params,
  searchParams,
}: {
  params: Promise<{ workspaceId: string; id: string }>;
  searchParams?: Promise<Record<string, string | string[] | undefined>>;
}) {
  const { workspaceId, id } = await params;
  const query: Record<string, string | string[] | undefined> = searchParams
    ? await searchParams
    : {};
  const token = await requireCredential();

  if (query.view && query.view !== "chat") redirect(workspacePath(workspaceId, `fleets/${id}`));
  const viewData = startChatData({workspaceId, fleetId: id, token});
  const [fleetResult, billing, workspaces, sessionClaims] = await Promise.all([
    loadFleet(workspaceId, id, token),
    getTenantBillingCached(token).catch(() => null),
    dashboardWorkspaces(token),
    claims(),
  ]);
  if (workspaces.kind === "rejected") return <RejectedSession sessionId={workspaces.sessionId} />;
  if (!fleetResult) notFound();
  if ("failure" in fleetResult) throw fleetResult.failure;

  const account = workspaces.items?.find(item => item.id === workspaceId)?.account.tenant_id ?? null;
  const viewer = typeof sessionClaims?.sub === "string" ? sessionClaims.sub : null;
  // afd_auth::scope::parse_claim separates a session token's scopes on literal spaces.
  const scopes = expandScopes(typeof sessionClaims?.scopes === "string" ? sessionClaims.scopes.split(" ") : []);
  const {schedules, triggers, access_restrictions, repositories, ...fields} = fleetResult.fleet;
  // The fleet detail includes these lists, but each list has its own read permission.
  const canReadAccess = Boolean(viewer && scopes.has(SCOPE.ACCESS_READ));
  const lists = {
    // Unread pages leave the list to the browser, which reads it whole and says why it cannot.
    schedules: viewer && scopes.has(SCOPE.SCHEDULE_READ)
      ? await listFleetSchedules(workspaceId, id, schedules, token).catch(() => undefined) : undefined,
    triggers: viewer && scopes.has(SCOPE.FLEET_READ) ? triggers : undefined,
    repositories: viewer && scopes.has(SCOPE.FLEET_READ) ? repositories : undefined,
  };
  const fleet = {
    ...fields,
    schedules: lists.schedules ?? [],
    triggers: lists.triggers ?? [],
    access_restrictions: canReadAccess ? access_restrictions : [],
    repositories: lists.repositories ?? [],
  };
  const {content, latestRun, models} = await loadChatView(workspaceId, fleet, viewData, viewer);
  return <div data-fleet-workspace className="flex h-full min-h-0 flex-1 flex-col overflow-clip">
    <FleetViewedTracker fleetId={fleet.id} status={fleet.status} />
    <FleetWorkspace account={account} workspace={workspaceId} fleet={workspaceFleetOf(fields, lists)} models={models} viewer={viewer}
      archived={fleet.status === AGENTSFLEET_STATUS.ARCHIVED}>
      <FleetHeader workspaceId={workspaceId} fleet={fleet} canGrant={scopes.has(SCOPE.FLEET_WRITE)} latestRun={latestRun}
        exhaustedAt={billing?.is_exhausted ? billing.exhausted_at : undefined} />
      <div className="flex h-full min-h-0 min-w-0 flex-1 flex-col overflow-clip">{content}</div>
    </FleetWorkspace>
  </div>;
}

async function loadFleet(workspaceId: string, id: string, token: string) {
  return getFleet(workspaceId, id, token).catch((error: unknown) => {
    if (error instanceof ApiError && (error.status === 400 || error.status === 404)) return null;
    // A parallel workspace read can explain this failure with a stale session.
    return { failure: error };
  });
}

async function loadChatView(
  workspaceId: string, fleet: FleetDetail,
  data: ChatViewData, viewer: string | null,
) {
  // The transcript is the one surface that genuinely wants the bodies: it
  // renders what was said. The thread read carries them in ONE request — the
  // list-then-one-detail-per-turn fan-out this view used to issue is gone. The
  // strip's first figures come off that same page, and its pending count off
  // the fleet detail the page already holds: the chat opens on two reads, and
  // the live tail moves both from there.
  const [threadResult, members, models] = await Promise.all([data.thread, data.members, data.models]);
  const turns = threadResult?.items ?? [];
  const initialSummary = buildRunSummary(fleet.status, threadResult, fleet.pending_approvals);
  const approvalsHref = `${workspacePath(workspaceId, `fleets/${fleet.id}`)}#fleet-approvals`;
  const catalogue: readonly WorkspaceModel[] = models ?? [];
  return {
    latestRun: initialSummary.latest,
    models: catalogue,
    content: <ChatView
      workspaceId={workspaceId}
      fleetId={fleet.id}
      schedules={fleet.schedules}
      senderLabel={fleet.name}
      lists={<FleetListSectionsDynamic workspace={workspaceId}><FleetNetworkSectionDynamic /></FleetListSectionsDynamic>}
      modelLabel={runtimeModelLabel(models, fleet.model_ref)}
      initial={turns}
      historyCursor={threadResult?.next_cursor ?? null}
      initialSummary={initialSummary}
      approvalsHref={approvalsHref}
      viewer={viewer}
      senderNames={namedMembers(members ?? [])}
    />,
  };
}

function workspaceFleetOf(
  {id, name, etag, model_ref, http_egress, package_domains}: FleetSettingsValue & {id: string},
  lists: FleetListSeed,
): FleetSettingsValue & FleetListSeed & {id: string} {
  return {id, name, etag, model_ref, http_egress, package_domains, ...lists};
}
