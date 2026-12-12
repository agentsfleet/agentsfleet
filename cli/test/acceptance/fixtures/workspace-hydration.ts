/**
 * Seed a live CLI login into a tmpdir-scoped `AGENTSFLEET_STATE_DIR` for the
 * acceptance suites.
 *
 * The suites mint a Clerk session JWT (`attachJwt`) and persist it directly to
 * `credentials.json`, matching pure OIDC login where the CLI authenticates
 * with its stored Clerk OIDC token.
 *
 * We also hydrate `workspaces.json`: the CLI populates it only inside the
 * login post-success branch (`hydrateWorkspacesAfterLogin`), which the
 * direct-JWT path never walks — so without it the read-only sweep sees an
 * empty local list even though the tenant has workspaces. This helper hits
 * `/v1/tenants/me/workspaces` with the bearer and writes the normalised
 * list. Returns the picked current workspace id so callers can chain into
 * `workspace use` (idempotent) or pass `--workspace` per command.
 */

import { isInstant } from "../../../src/lib/instant.ts";
import fs from "node:fs/promises";
import path from "node:path";

const TENANT_WORKSPACES_PATH = "/v1/tenants/me/workspaces";
const ERROR_DETAIL_MAX_CHARS = 200;

export interface HydratedWorkspace {
  readonly workspace_id: string;
  readonly name: string | null;
  readonly created_at: string;
}

export interface HydrateOptions {
  readonly apiUrl: string;
  readonly token: string;
  readonly stateDir: string;
}

export interface HydrateResult {
  readonly currentWorkspaceId: string;
  readonly workspaces: ReadonlyArray<HydratedWorkspace>;
  readonly token: string;
}

interface RawWorkspaceItem {
  workspace_id?: unknown;
  id?: unknown;
  name?: unknown;
  created_at?: unknown;
  account?: { tenant_id?: unknown } | null;
}

function normalizeWorkspace(
  item: RawWorkspaceItem | null | undefined,
  fallbackCreatedAt: string,
): HydratedWorkspace | null {
  if (!item || typeof item !== "object") return null;
  const workspaceId = typeof item.workspace_id === "string"
    ? item.workspace_id
    : typeof item.id === "string" ? item.id : null;
  if (!workspaceId) return null;
  return {
    workspace_id: workspaceId,
    name: typeof item.name === "string" ? item.name : null,
    created_at: isInstant(item.created_at) ? item.created_at : fallbackCreatedAt,
  };
}

export async function hydrateWorkspacesForToken(opts: HydrateOptions): Promise<HydrateResult> {
  const { apiUrl, token, stateDir } = opts;
  if (!apiUrl) throw new Error("hydrateWorkspacesForToken: apiUrl required");
  if (!token) throw new Error("hydrateWorkspacesForToken: token required");
  if (!stateDir) throw new Error("hydrateWorkspacesForToken: stateDir required");

  const res = await fetch(`${apiUrl}${TENANT_WORKSPACES_PATH}`, {
    method: "GET",
    headers: {
      Authorization: `Bearer ${token}`,
      "Content-Type": "application/json",
    },
  });
  if (!res.ok) {
    const detail = await res.text().catch(() => "");
    throw new Error(`workspace hydrate ${res.status}: ${detail.slice(0, ERROR_DETAIL_MAX_CHARS)}`);
  }
  const body = await res.json() as { items?: unknown; tenant_id?: unknown };
  if (typeof body.tenant_id !== "string" || body.tenant_id.length === 0) {
    throw new Error("hydrateWorkspacesForToken: response missing tenant_id");
  }
  const fallbackCreatedAt = new Date().toISOString();
  const rawItems: RawWorkspaceItem[] = Array.isArray(body?.items) ? body.items as RawWorkspaceItem[] : [];
  const items: HydratedWorkspace[] = rawItems
    .map((item) => normalizeWorkspace(item, fallbackCreatedAt))
    .filter((w): w is HydratedWorkspace => w !== null);
  // The person's own workspace is the first in their own tenant, as `login`
  // chooses. A workspace they joined in another tenant can sort ahead of it;
  // a member may act there, but the suites own what they create, so they
  // start in the person's own.
  const own = rawItems.find((item) => item?.account?.tenant_id === body.tenant_id);
  const ownId = own ? normalizeWorkspace(own, fallbackCreatedAt)?.workspace_id : undefined;
  const first = items.find((workspace) => workspace.workspace_id === ownId) ?? items[0];
  if (!first) {
    throw new Error("hydrateWorkspacesForToken: tenant has no workspaces — fixture identity is mis-bootstrapped");
  }
  const current_workspace_id = first.workspace_id;
  const payload = { tenant_id: body.tenant_id, current_workspace_id, items };

  await fs.mkdir(stateDir, { recursive: true });
  const target = path.join(stateDir, "workspaces.json");
  await fs.writeFile(target, `${JSON.stringify(payload, null, 2)}\n`, { mode: 0o600 });

  // Matches src/lib/state.ts Credentials and pure OIDC login persistence.
  const credentials = {
    token,
    refresh_token: null,
    expires_at: null,
    issuer: null,
    client_id: null,
    saved_at: Date.now(),
    api_url: apiUrl,
  };
  const credentialsTarget = path.join(stateDir, "credentials.json");
  await fs.writeFile(credentialsTarget, `${JSON.stringify(credentials, null, 2)}\n`, { mode: 0o600 });

  return { currentWorkspaceId: current_workspace_id, workspaces: items, token };
}
