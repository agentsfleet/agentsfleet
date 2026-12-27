/**
 * access.ts — the wire side of workspace-default access: per-fleet access
 * projections, per-fleet access restrictions, human `access_restore` cards,
 * and tenant billing.
 */
import type { ApprovalGate } from "@/lib/api/approvals";
import type { TenantBilling, TenantBillingChargesResponse } from "@/lib/types";
import { z } from "zod";
import { APPROVAL_GATE_TYPE, APPROVAL_STATUS } from "@/lib/api/approvals-types";
import {
  ACCESS_STATUS,
  AccessEntrySchema,
  AccessRestrictionSchema,
  type FleetAccessEntry,
  type FleetAccessRestriction,
} from "@/lib/api/fleet-detail";
import { clientFor, type ClientHandle } from "./api-client";

const ApprovalGateSchema = z.object({
  gate_id: z.string(),
  fleet_id: z.string(),
  fleet_name: z.string(),
  workspace_id: z.string(),
  action_id: z.string(),
  tool_name: z.string(),
  action_name: z.string(),
  gate_type: z.string(),
  proposed_action: z.string(),
  evidence: z.record(z.string(), z.unknown()),
  blast_radius: z.string(),
  status: z.string(),
  detail: z.string(),
  created_at: z.string(),
  resolved_at: z.string().nullable(),
  resolved_by: z.string(),
  resolved_by_name: z.string(),
});
const ApprovalsListSchema = z.object({
  items: z.array(ApprovalGateSchema),
  next_cursor: z.string().nullable(),
});

/**
 * The gate kind the daemon raises when a fleet asks to lift a per-fleet
 * restriction (`afd_api_wire::approval::GATE_TYPE_ACCESS_RESTORE`).
 */
const KIND_ACCESS_RESTORE = APPROVAL_GATE_TYPE.ACCESS;
const KIND_QUESTION = APPROVAL_GATE_TYPE.QUESTION;

export const APP_SERVICE_LINEAR = "linear";
/** Mirrors `afd_credential::secrets::app::SLACK_APP`. */
export const APP_SERVICE_SLACK = "slack";
export const APP_SERVICE_JIRA = "jira";
export const APP_SERVICE_ZOHO = "zoho";
export const APP_SERVICE_PUSHOVER = "pushover";

const EVIDENCE_SERVICE = "service";

const APPROVALS_PATH = (workspaceId: string) => `/v1/workspaces/${workspaceId}/approvals`;
const ACCESS_PATH = (workspaceId: string, fleetId: string) =>
  `/v1/workspaces/${workspaceId}/fleets/${fleetId}/access`;
const RESTRICTIONS_PATH = (workspaceId: string, fleetId: string) =>
  `/v1/workspaces/${workspaceId}/fleets/${fleetId}/access-restrictions`;
const TENANT_BILLING_PATH = "/v1/tenants/me/billing";
const TENANT_CHARGES_PATH = `${TENANT_BILLING_PATH}/charges`;
const CHARGES_PAGE_LIMIT = 100;

/** Every `access_restore` card the workspace holds for one fleet, newest first. */
export async function listGatesForFleet(
  handle: ClientHandle,
  workspaceId: string,
  fleetId: string,
): Promise<ApprovalGate[]> {
  const query = new URLSearchParams({ fleet_id: fleetId, gate_type: KIND_ACCESS_RESTORE });
  const page = ApprovalsListSchema.parse(
    await clientFor(handle).get<unknown>(`${APPROVALS_PATH(workspaceId)}?${query.toString()}`),
  );
  return page.items;
}

export async function pendingGateFor(
  handle: ClientHandle,
  workspaceId: string,
  fleetId: string,
): Promise<ApprovalGate | null> {
  const pending = (await listGatesForFleet(handle, workspaceId, fleetId)).filter(
    (gate) => gate.status === APPROVAL_STATUS.PENDING,
  );
  if (pending.length === 0) return null;
  if (pending.length > 1) {
    throw new Error(
      `fleet ${fleetId} holds ${pending.length} pending ${KIND_ACCESS_RESTORE} cards; ` +
        "the daemon permits one actionable card per (fleet, resource)",
    );
  }
  return pending[0] ?? null;
}

/** Pending `question` card raised by `ask_user` for one fleet, if any. */
export async function pendingQuestionGateFor(
  handle: ClientHandle,
  workspaceId: string,
  fleetId: string,
): Promise<ApprovalGate | null> {
  const query = new URLSearchParams({ fleet_id: fleetId, gate_type: KIND_QUESTION });
  const page = ApprovalsListSchema.parse(
    await clientFor(handle).get<unknown>(`${APPROVALS_PATH(workspaceId)}?${query.toString()}`),
  );
  return page.items.find((gate) => gate.status === APPROVAL_STATUS.PENDING) ?? null;
}

/** Answers a pending `question` gate via the tenant approval resolution route. */
export async function answerQuestionGate(
  handle: ClientHandle,
  workspaceId: string,
  gateId: string,
  answer: string,
): Promise<void> {
  await clientFor(handle).post(`${APPROVALS_PATH(workspaceId)}/${gateId}/answer`, { answer });
}

export { ACCESS_STATUS };
export type { FleetAccessEntry, FleetAccessRestriction };

const AccessListSchema = z.object({ items: z.array(AccessEntrySchema) });

export async function listAccessForFleet(
  handle: ClientHandle,
  workspaceId: string,
  fleetId: string,
): Promise<FleetAccessEntry[]> {
  return AccessListSchema.parse(await clientFor(handle).get<unknown>(ACCESS_PATH(workspaceId, fleetId))).items;
}

export async function restrictAccessForFleet(
  handle: ClientHandle,
  workspaceId: string,
  fleetId: string,
  name: string,
  namespace = "vault",
): Promise<FleetAccessRestriction> {
  return AccessRestrictionSchema.parse(
    await clientFor(handle).post<unknown>(RESTRICTIONS_PATH(workspaceId, fleetId), { namespace, name }),
  );
}

export function serviceOn(gate: ApprovalGate): string | null {
  const service = gate.evidence[EVIDENCE_SERVICE];
  return typeof service === "string" ? service : null;
}

export async function readTenantBilling(handle: ClientHandle): Promise<TenantBilling> {
  return clientFor(handle).get<TenantBilling>(TENANT_BILLING_PATH);
}

export async function chargedToFleets(
  handle: ClientHandle,
  fleetIds: readonly string[],
): Promise<bigint> {
  const wanted = new Set(fleetIds);
  const page = await clientFor(handle).get<TenantBillingChargesResponse>(
    `${TENANT_CHARGES_PATH}?limit=${CHARGES_PAGE_LIMIT}`,
  );
  return page.items
    .filter((row) => row.fleet_id !== null && wanted.has(row.fleet_id))
    .reduce((total, row) => total + BigInt(row.credit_deducted_nanos), 0n);
}
