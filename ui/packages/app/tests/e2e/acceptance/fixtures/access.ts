/**
 * access.ts — the wire side of workspace-default access: per-fleet access
 * projections, per-fleet access restrictions, human `access_restore` cards,
 * synthetic connector handles for Connected apps journeys, and tenant billing.
 */
import { z } from "zod";
import { clientFor, type ClientHandle } from "./api-client";
import type { ApprovalGate, ApprovalsListResponse } from "@/lib/api/approvals";
import {
  ACCESS_STATUS,
  AccessEntrySchema,
  AccessRestrictionSchema,
  type FleetAccessEntry,
  type FleetAccessRestriction,
} from "@/lib/api/fleet-detail";
import { APPROVAL_GATE_TYPE, APPROVAL_STATUS } from "@/lib/api/approvals-types";
import type { TenantBilling, TenantBillingChargesResponse } from "@/lib/types";

/**
 * The gate kind the daemon raises when a fleet asks to lift a per-fleet
 * restriction (`afd_api_wire::approval::GATE_TYPE_ACCESS_RESTORE`).
 */
const KIND_ACCESS_RESTORE = APPROVAL_GATE_TYPE.ACCESS;

export const CONNECTOR_SERVICE_LINEAR = "linear";
/** Mirrors `afd_credential::secrets::connector::SLACK_INTEGRATION`. */
export const CONNECTOR_SERVICE_SLACK = "slack";
export const CONNECTOR_SERVICE_JIRA = "jira";
export const CONNECTOR_SERVICE_ZOHO = "zoho";

const FIELD_INTEGRATION = "integration";
const FIELD_REFRESH_TOKEN = "refresh_token";
const FIELD_TEAM_ID = "team_id";
const FIELD_TEAM_NAME = "team_name";
const FIELD_BOT_TOKEN = "bot_token";
const EVIDENCE_SERVICE = "service";

export const CONNECTOR_CREDENTIAL_NAME = CONNECTOR_SERVICE_LINEAR;

export interface ConnectorHandle {
  readonly name: string;
  readonly data: Readonly<Record<string, string>>;
}

const LINEAR_HANDLE: ConnectorHandle = {
  name: CONNECTOR_CREDENTIAL_NAME,
  data: { [FIELD_INTEGRATION]: CONNECTOR_SERVICE_LINEAR, [FIELD_REFRESH_TOKEN]: CONNECTOR_SERVICE_LINEAR },
};

export const SLACK_TEAM_NAME = "Support desk";

export const SLACK_HANDLE: ConnectorHandle = {
  name: CONNECTOR_SERVICE_SLACK,
  data: {
    [FIELD_INTEGRATION]: CONNECTOR_SERVICE_SLACK,
    [FIELD_TEAM_ID]: "support-desk",
    [FIELD_TEAM_NAME]: SLACK_TEAM_NAME,
    [FIELD_BOT_TOKEN]: CONNECTOR_SERVICE_SLACK,
  },
};

const SECRETS_PATH = (workspaceId: string) => `/v1/workspaces/${workspaceId}/secrets`;
const APPROVALS_PATH = (workspaceId: string) => `/v1/workspaces/${workspaceId}/approvals`;
const ACCESS_PATH = (workspaceId: string, fleetId: string) =>
  `/v1/workspaces/${workspaceId}/fleets/${fleetId}/access`;
const RESTRICTIONS_PATH = (workspaceId: string, fleetId: string) =>
  `/v1/workspaces/${workspaceId}/fleets/${fleetId}/access-restrictions`;
const TENANT_BILLING_PATH = "/v1/tenants/me/billing";
const TENANT_CHARGES_PATH = `${TENANT_BILLING_PATH}/charges`;
const CHARGES_PAGE_LIMIT = 100;

export async function ensureConnectorHandle(
  handle: ClientHandle,
  workspaceId: string,
  connector: ConnectorHandle = LINEAR_HANDLE,
): Promise<void> {
  const client = clientFor(handle);
  try {
    await client.post(SECRETS_PATH(workspaceId), { name: connector.name, data: connector.data });
    return;
  } catch (refused) {
    const stored = await client.get<{ secrets: { name: string }[] }>(SECRETS_PATH(workspaceId));
    if (!stored.secrets.some((secret) => secret.name === connector.name)) throw refused;
  }
}

/** Every `access_restore` card the workspace holds for one fleet, newest first. */
export async function listGatesForFleet(
  handle: ClientHandle,
  workspaceId: string,
  fleetId: string,
): Promise<ApprovalGate[]> {
  const query = new URLSearchParams({ fleet_id: fleetId, gate_type: KIND_ACCESS_RESTORE });
  const page = await clientFor(handle).get<ApprovalsListResponse>(
    `${APPROVALS_PATH(workspaceId)}?${query.toString()}`,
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

export async function allowAccessForFleet(
  handle: ClientHandle,
  workspaceId: string,
  fleetId: string,
  restrictionId: string,
): Promise<void> {
  await clientFor(handle).delete(`${RESTRICTIONS_PATH(workspaceId, fleetId)}/${restrictionId}`);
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
