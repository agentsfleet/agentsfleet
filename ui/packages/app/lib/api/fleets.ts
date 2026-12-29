import { request, requestWithEtag } from "./client";
import type { SteerAccepted, SteerRequest } from "./fleets-types";
import { FleetDetailSchema, FleetListSchema, type NativeFleetDetail } from "./fleet-detail";
import { matchesResourceEtag } from "./etag";
import { workspacePath } from "../workspace-routes";
import { walkList } from "./list-walk";
import { QUERY_STARTING_AFTER } from "./paging";
import { SchedulePageSchema, type Schedule, type SchedulePage } from "./schedule-types";
import { fleetPath, fleetsPath } from "./fleet-paths";
import type {
  Fleet,
  FleetDetail,
  FleetListResponse,
} from "../types";


export type { Fleet, FleetDetail, FleetListResponse };

export const FLEET_ETAG_REQUIRED = "Fleet response must include a non-empty ETag";

function requireFleetEtag(etag: string | null | undefined): string {
  if (etag == null || etag.trim().length === 0) throw new Error(FLEET_ETAG_REQUIRED);
  return etag;
}

export async function listFleets(
  workspaceId: string,
  token: string,
  opts?: { starting_after?: string; limit?: number; signal?: AbortSignal },
): Promise<FleetListResponse> {
  const params = new URLSearchParams();
  if (opts?.starting_after) params.set(QUERY_STARTING_AFTER, opts.starting_after);
  if (opts?.limit != null) params.set("limit", String(opts.limit));
  const qs = params.toString();
  const path = qs ? `${fleetsPath(workspaceId)}?${qs}` : fleetsPath(workspaceId);
  return FleetListSchema.parse(await request<unknown>(path, { method: "GET", signal: opts?.signal }, token));
}

/** Both entry routes open the first fleet in the daemon's order, or the composer. */
export async function defaultFleetPath(workspaceId: string, token: string, signal?: AbortSignal): Promise<string> {
  const { items } = await listFleets(workspaceId, token, { limit: 1, signal });
  return workspacePath(workspaceId, items[0] ? `fleets/${items[0].id}` : "fleets/new");
}

export async function getFleet(
  workspaceId: string,
  fleetId: string,
  token: string,
): Promise<{ fleet: NativeFleetDetail; etag: string }> {
  const { data, etag } = await requestWithEtag<unknown>(
    fleetPath(workspaceId, fleetId),
    { method: "GET" },
    token,
  );
  const tag = requireFleetEtag(etag);
  const fleet = FleetDetailSchema.parse(data);
  if (!matchesResourceEtag(fleet.etag, tag)) throw new Error("Fleet body and response ETag disagree");
  return { fleet, etag: fleet.etag };
}

/** Every schedule of a fleet, going on from the first page the fleet itself carries. */
export async function listFleetSchedules(workspaceId: string, fleetId: string, first: SchedulePage, token: string): Promise<Schedule[]> {
  const {items} = await walkList("schedule list", async cursor => cursor === null ? first : SchedulePageSchema.parse(await request<unknown>(
    `${fleetPath(workspaceId, fleetId)}/schedules?${new URLSearchParams({[QUERY_STARTING_AFTER]: cursor})}`, {method: "GET"}, token)));
  return items;
}

// `archived` is terminal, and a PATCH on an archived fleet answers 409 `UZ-AGT-020`.
export type FleetStatusSettable = "archived";

export type FleetStatusUpdate = NativeFleetDetail;

export async function setFleetStatus(
  workspaceId: string,
  fleetId: string,
  status: FleetStatusSettable,
  ifMatch: string,
  token: string,
): Promise<FleetStatusUpdate> {
  const value = await request<unknown>(
    fleetPath(workspaceId, fleetId),
    { method: "PATCH", headers: {"If-Match": requireFleetEtag(ifMatch)}, body: JSON.stringify({ status }) },
    token,
  );
  return FleetDetailSchema.parse(value);
}

// DELETE /v1/workspaces/{ws}/fleets/{id}
// Hard-purge in any status: the daemon ends live work itself, so nothing is
// archived first. 204 on success; UZ-AGT-009 (404) if the fleet is missing.
export async function deleteFleet(
  workspaceId: string,
  fleetId: string,
  ifMatch: string,
  token: string,
): Promise<void> {
  return request<void>(
    fleetPath(workspaceId, fleetId),
    { method: "DELETE", headers: {"If-Match": requireFleetEtag(ifMatch)} },
    token,
  );
}

// POST /v1/workspaces/{ws}/fleets/{id}/messages
// Submits a steer message — the user's natural-language nudge during a
// running stage or to start a new one. Returns the synthesized turn_id, and
// whether it answers an earlier send, so the caller can reconcile its
// optimistic UI frame against the live SSE stream's matching TURN_RECEIVED —
// or read a replayed turn that ran before the page saw it. The body carries the caller's
// operation id, so a resend of the same operation is answered with the first turn.
export async function steerFleet(
  workspaceId: string,
  fleetId: string,
  steer: SteerRequest,
  token: string,
): Promise<SteerAccepted> {
  return request<SteerAccepted>(
    `${fleetPath(workspaceId, fleetId)}/messages`,
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(steer),
    },
    token,
  );
}
