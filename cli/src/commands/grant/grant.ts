// Integration Grant CLI commands — Effect-shaped.
//
// agentsfleet fleet grants list   --fleet <id>              → list grants for a fleet
// agentsfleet fleet grants revoke --fleet <id> <grant_id>   → revoke a grant immediately

import { Effect } from "effect";
import { instantCell } from "../../output/index.ts";
import { HttpClient } from "../../services/http-client.ts";
import { OUTPUT_FORMAT, Output } from "../../services/output.ts";
import { HTTP_METHOD } from "../../constants/http-method.ts";
import {
  requireValidId,
  requireValue,
  requireWorkspaceId,
  resolveAuthToken,
} from "../workspace/guards.ts";
import { wsGrantsListPath, wsGrantPath } from "../../lib/api-paths.ts";

const GRANT_ID_FIELD = "id";

// `Grant` in `GET F/integration-grants`: one host, secret or integration the fleet
// asked for, and whether a person approved it.
interface GrantRow {
  readonly id?: string | null;
  readonly kind?: string | null;
  readonly name?: string | null;
  readonly status?: string | null;
  readonly approved_at?: string | null;
}

interface GrantListResponse {
  readonly items?: ReadonlyArray<GrantRow>;
}

// A grant carries no creation time, so the table has no age column.
const GRANT_SPEC = {
  name: { key: "name", label: "NAME" },
  id: { key: GRANT_ID_FIELD },
  domain: [
    { key: "kind", label: "KIND" },
    { key: "status", label: "STATUS" },
    { key: "approved_at", label: "APPROVED_AT" },
  ],
  ageKey: null,
} as const;

const NO_GRANTS = "no access grants found" as const;
const GRANTS_LISTED = "Access grants" as const;

export const grantListEffectFromArgs = Effect.fn("grant.list")(function* (
  fleetIdPositional: string | undefined,
  fleetIdFlag: string | undefined,
) {
  const output = yield* Output;
  const http = yield* HttpClient;
  const workspaceId = yield* requireWorkspaceId;
  const token = yield* resolveAuthToken;
  const fleetId = yield* requireValue(
    fleetIdFlag ?? fleetIdPositional,
    FLEET_REQUIRED,
    GRANT_LIST_USAGE,
  );

  const res = yield* http.request<GrantListResponse>({
    path: wsGrantsListPath(workspaceId, fleetId),
    token,
  });

  const grants = res.items ?? [];

  if (output.format !== OUTPUT_FORMAT.text) {
    // Spread, not a re-key: the machine payload stays byte-identical to
    // what `printJson(res)` emitted, so a script reading `.items` is
    // unaffected by the renderer changing underneath it.
    yield* output.success(GRANTS_LISTED, { ...res });
    return;
  }
  if (grants.length === 0) {
    yield* output.info(NO_GRANTS);
    return;
  }
  yield* output.printEntityTable(
    GRANT_SPEC,
    grants.map((g) => ({
      name: g.name ?? "",
      kind: g.kind ?? "",
      status: g.status ?? "",
      approved_at: instantCell(g.approved_at),
      id: g.id ?? "",
    })),
  );
});

const FIELD_FLEET_ID = "fleet_id" as const;

/** What a revoked grant means for the fleet, said once. */
const deletedNotice = (grantId: string): string =>
  `Grant ${grantId} revoked. This takes effect from the fleet's next run; a run in progress keeps what it was issued.`;

export const grantDeleteEffectFromArgs = Effect.fn("grant.delete")(function* (
  fleetIdFlag: string | undefined,
  grantIdPositional: string | undefined,
) {
  const output = yield* Output;
  const http = yield* HttpClient;
  const workspaceId = yield* requireWorkspaceId;
  const token = yield* resolveAuthToken;
  const fleetIdRaw = yield* requireValue(
    fleetIdFlag,
    FLEET_REQUIRED,
    GRANT_DELETE_USAGE,
  );
  const fleetId = yield* requireValidId(fleetIdRaw, FIELD_FLEET_ID, GRANT_DELETE_USAGE);
  const grantIdRaw = yield* requireValue(
    grantIdPositional,
    GRANT_ID_REQUIRED,
    GRANT_DELETE_USAGE,
  );
  const grantId = yield* requireValidId(grantIdRaw, GRANT_ID_FIELD, GRANT_DELETE_USAGE);

  yield* http.request<unknown>({
    path: wsGrantPath(workspaceId, fleetId, grantId),
    method: HTTP_METHOD.delete,
    token,
  });

  yield* output.success(deletedNotice(grantId), { deleted: true, id: grantId });
});
const FLEET_REQUIRED = "--fleet <id> is required" as const;
const GRANT_ID_REQUIRED = "<grant_id> is required" as const;
const GRANT_LIST_USAGE = "usage: agentsfleet fleet grants list --fleet <id>" as const;
const GRANT_DELETE_USAGE =
  "usage: agentsfleet fleet grants revoke <grant_id> --fleet <id>" as const;
