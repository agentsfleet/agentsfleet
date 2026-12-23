// Per-fleet workspace access & opt-out restriction commands — Effect-shaped.
//
// agentsfleet fleet access list     --fleet <id>
// agentsfleet fleet access restrict <name> --fleet <id> [--namespace vault|mcp]
// agentsfleet fleet access allow    <restriction_id> --fleet <id>

import { Effect } from "effect";
import { EMPTY_CELL, instantCell } from "../../output/index.ts";
import { HttpClient } from "../../services/http-client.ts";
import { OUTPUT_FORMAT, Output } from "../../services/output.ts";
import { HTTP_METHOD } from "../../constants/http-method.ts";
import {
  requireValidId,
  requireValue,
  requireWorkspaceId,
  resolveAuthToken,
} from "../workspace/guards.ts";
import {
  wsFleetAccessPath,
  wsFleetAccessRestrictionPath,
  wsFleetAccessRestrictionsPath,
} from "../../lib/api-paths.ts";

export const ACCESS_NAMESPACES = ["vault", "mcp"] as const;
export type AccessNamespace = (typeof ACCESS_NAMESPACES)[number];

const FIELD_FLEET_ID = "fleet_id" as const;
const RESTRICTION_ID_FIELD = "id" as const;

interface AccessEntryRow {
  readonly restriction_id?: string | null;
  readonly namespace?: string | null;
  readonly resource_type?: string | null;
  readonly name?: string | null;
  readonly label?: string | null;
  readonly host?: string | null;
  readonly status?: string | null;
  readonly pending_gate_id?: string | null;
  readonly restricted_at?: string | null;
}

interface AccessListResponse {
  readonly items?: ReadonlyArray<AccessEntryRow>;
}

interface AccessRestrictionResponse {
  readonly id?: string;
  readonly namespace?: string;
  readonly name?: string;
  readonly created_at?: string;
}

const ACCESS_SPEC = {
  name: { key: "name", label: "NAME" },
  id: { key: RESTRICTION_ID_FIELD },
  domain: [
    { key: "resource_type", label: "TYPE" },
    { key: "status", label: "STATUS" },
    { key: "restricted_at", label: "RESTRICTED_AT" },
  ],
  ageKey: null,
} as const;

const NO_ACCESS = "no workspace apps, secrets, or MCP servers configured" as const;
const ACCESS_LISTED = "Fleet access" as const;
const FLEET_REQUIRED = "--fleet <id> is required" as const;
const NAME_REQUIRED = "<name> is required" as const;
const RESTRICTION_ID_REQUIRED = "<restriction_id> is required" as const;
const ACCESS_LIST_USAGE = "usage: agentsfleet fleet access list --fleet <id>" as const;
const ACCESS_RESTRICT_USAGE =
  "usage: agentsfleet fleet access restrict <name> --fleet <id> [--namespace vault|mcp]" as const;
const ACCESS_ALLOW_USAGE =
  "usage: agentsfleet fleet access allow <restriction_id> --fleet <id>" as const;

export const accessListEffectFromArgs = Effect.fn("access.list")(function* (
  fleetIdPositional: string | undefined,
  fleetIdFlag: string | undefined,
) {
  const output = yield* Output;
  const http = yield* HttpClient;
  const workspaceId = yield* requireWorkspaceId;
  const token = yield* resolveAuthToken;
  const fleetIdRaw = yield* requireValue(
    fleetIdFlag ?? fleetIdPositional,
    FLEET_REQUIRED,
    ACCESS_LIST_USAGE,
  );
  const fleetId = yield* requireValidId(fleetIdRaw, FIELD_FLEET_ID, ACCESS_LIST_USAGE);

  const res = yield* http.request<AccessListResponse>({
    path: wsFleetAccessPath(workspaceId, fleetId),
    token,
  });

  const items = res.items ?? [];

  if (output.format !== OUTPUT_FORMAT.text) {
    yield* output.success(ACCESS_LISTED, { ...res });
    return;
  }
  if (items.length === 0) {
    yield* output.info(NO_ACCESS);
    return;
  }
  yield* output.printEntityTable(
    ACCESS_SPEC,
    items.map((item) => ({
      name: item.name ?? "",
      resource_type: item.resource_type ?? "",
      status: item.status ?? "",
      restricted_at: instantCell(item.restricted_at),
      id: item.restriction_id ?? EMPTY_CELL,
    })),
  );
});

export const accessRestrictEffectFromArgs = Effect.fn("access.restrict")(function* (
  fleetIdFlag: string | undefined,
  namePositional: string | undefined,
  namespaceFlag: AccessNamespace | undefined,
) {
  const output = yield* Output;
  const http = yield* HttpClient;
  const workspaceId = yield* requireWorkspaceId;
  const token = yield* resolveAuthToken;
  const fleetIdRaw = yield* requireValue(
    fleetIdFlag,
    FLEET_REQUIRED,
    ACCESS_RESTRICT_USAGE,
  );
  const fleetId = yield* requireValidId(fleetIdRaw, FIELD_FLEET_ID, ACCESS_RESTRICT_USAGE);
  const name = yield* requireValue(namePositional, NAME_REQUIRED, ACCESS_RESTRICT_USAGE);
  const namespace = namespaceFlag ?? "vault";

  const created = yield* http.request<AccessRestrictionResponse>({
    path: wsFleetAccessRestrictionsPath(workspaceId, fleetId),
    method: HTTP_METHOD.post,
    body: { namespace, name },
    token,
  });

  yield* output.success(restrictedNotice(name, created.id ?? ""), { ...created });
});

export const accessAllowEffectFromArgs = Effect.fn("access.allow")(function* (
  fleetIdFlag: string | undefined,
  restrictionIdPositional: string | undefined,
) {
  const output = yield* Output;
  const http = yield* HttpClient;
  const workspaceId = yield* requireWorkspaceId;
  const token = yield* resolveAuthToken;
  const fleetIdRaw = yield* requireValue(
    fleetIdFlag,
    FLEET_REQUIRED,
    ACCESS_ALLOW_USAGE,
  );
  const fleetId = yield* requireValidId(fleetIdRaw, FIELD_FLEET_ID, ACCESS_ALLOW_USAGE);
  const restrictionIdRaw = yield* requireValue(
    restrictionIdPositional,
    RESTRICTION_ID_REQUIRED,
    ACCESS_ALLOW_USAGE,
  );
  const restrictionId = yield* requireValidId(
    restrictionIdRaw,
    RESTRICTION_ID_FIELD,
    ACCESS_ALLOW_USAGE,
  );

  yield* http.request<unknown>({
    path: wsFleetAccessRestrictionPath(workspaceId, fleetId, restrictionId),
    method: HTTP_METHOD.delete,
    token,
  });

  yield* output.success(restoredNotice(restrictionId), { deleted: true, id: restrictionId });
});

const restrictedNotice = (name: string, id: string): string =>
  `Restricted ${name} (${id}). This takes effect from the fleet's next run; a run in progress keeps what it was issued.`;

const restoredNotice = (restrictionId: string): string =>
  `Access restriction ${restrictionId} removed. Workspace access is restored from the fleet's next run; a run in progress keeps what it was issued.`;
