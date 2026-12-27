/**
 * Seed a live CLI login into a tmpdir-scoped `AGENTSFLEET_STATE_DIR` for the
 * acceptance suites.
 *
 * Uses the preflight workspace payload cached in `AGENTSFLEET_CLI_SESSION_CACHE`
 * when present so parallel specs avoid repeating identical `/v1/tenants/me/workspaces`
 * GETs, and writes `workspaces.json` + `credentials.json` directly on disk.
 */

import type { CachedWorkspacePayload } from "./session-cache.ts";
import fs from "node:fs/promises";
import path from "node:path";
import { Schema } from "effect";
import { isInstant } from "../../../src/lib/instant.ts";
import { readCachedWorkspaces } from "./session-cache.ts";

const TENANT_WORKSPACES_PATH = "/v1/tenants/me/workspaces";
const ERROR_DETAIL_MAX_CHARS = 200;
const REQUEST_TIMEOUT_MS = 30_000;

const WorkspacesOnDiskSchema = Schema.Struct({
  tenant_id: Schema.String,
  current_workspace_id: Schema.String,
  items: Schema.Array(Schema.Struct({
    workspace_id: Schema.String,
    name: Schema.NullOr(Schema.String),
    created_at: Schema.String,
  })),
});

export interface HydratedWorkspace {
  readonly workspace_id: string;
  readonly name: string | null;
  readonly created_at: string;
  readonly joined?: boolean;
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

export async function fetchWorkspacePayload(
  apiUrl: string,
  token: string,
): Promise<CachedWorkspacePayload> {
  const res = await fetch(`${apiUrl}${TENANT_WORKSPACES_PATH}`, {
    method: "GET",
    headers: {
      Authorization: `Bearer ${token}`,
      "Content-Type": "application/json",
    },
    signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS),
  });
  if (!res.ok) {
    const detail = await res.text().catch(() => "");
    throw new Error(`workspace hydrate ${res.status}: ${detail.slice(0, ERROR_DETAIL_MAX_CHARS)}`);
  }
  const body = await res.json() as { items?: unknown; tenant_id?: unknown };
  if (typeof body.tenant_id !== "string" || body.tenant_id.length === 0) {
    throw new Error("hydrateWorkspacesForToken: response missing tenant_id");
  }
  const tenantId = body.tenant_id;
  const fallbackCreatedAt = new Date().toISOString();
  const rawItems: RawWorkspaceItem[] = Array.isArray(body?.items) ? body.items as RawWorkspaceItem[] : [];
  const items: HydratedWorkspace[] = rawItems
    .map((item) => normalizeWorkspace(item, tenantId, fallbackCreatedAt))
    .filter((w): w is HydratedWorkspace => w !== null);
  const own = items.find((workspace) => workspace.joined !== true);
  const first = own ?? items[0];
  if (!first) {
    throw new Error("hydrateWorkspacesForToken: tenant has no workspaces — fixture identity is mis-bootstrapped");
  }
  return {
    tenant_id: tenantId,
    current_workspace_id: first.workspace_id,
    items,
  };
}

export async function hydrateWorkspacesForToken(opts: HydrateOptions): Promise<HydrateResult> {
  const { apiUrl, token, stateDir } = opts;
  if (!apiUrl) throw new Error("hydrateWorkspacesForToken: apiUrl required");
  if (!token) throw new Error("hydrateWorkspacesForToken: token required");
  if (!stateDir) throw new Error("hydrateWorkspacesForToken: stateDir required");

  const payload = readCachedWorkspaces(apiUrl, token) ?? await fetchWorkspacePayload(apiUrl, token);
  await writeHydratedState(stateDir, apiUrl, token, payload);
  return { currentWorkspaceId: payload.current_workspace_id, workspaces: payload.items, token };
}

export async function writeCurrentWorkspace(stateDir: string, workspaceId: string): Promise<void> {
  const target = path.join(stateDir, "workspaces.json");
  const current = Schema.decodeUnknownSync(WorkspacesOnDiskSchema)(await Bun.file(target).json());
  const updated = { ...current, current_workspace_id: workspaceId };
  // `node:fs/promises` writeFile preserves `mode: 0o600`; `Bun.write` ignores `mode`.
  await fs.writeFile(target, `${JSON.stringify(updated, null, 2)}\n`, { mode: 0o600 });
}

async function writeHydratedState(
  stateDir: string,
  apiUrl: string,
  token: string,
  payload: CachedWorkspacePayload,
): Promise<void> {
  await fs.mkdir(stateDir, { recursive: true });
  const target = path.join(stateDir, "workspaces.json");
  const workspacesOnDisk = {
    tenant_id: payload.tenant_id,
    current_workspace_id: payload.current_workspace_id,
    items: payload.items.map(({ workspace_id, name, created_at }) => ({ workspace_id, name, created_at })),
  };
  const credentials = {
    token,
    refresh_token: null,
    expires_at: null,
    issuer: null,
    client_id: null,
    saved_at: Date.now(),
    api_url: apiUrl,
  };
  await Promise.all([
    fs.writeFile(target, `${JSON.stringify(workspacesOnDisk, null, 2)}\n`, { mode: 0o600 }),
    fs.writeFile(path.join(stateDir, "credentials.json"), `${JSON.stringify(credentials, null, 2)}\n`, { mode: 0o600 }),
  ]);
}

function normalizeWorkspace(
  item: RawWorkspaceItem | null | undefined,
  tenantId: string,
  fallbackCreatedAt: string,
): HydratedWorkspace | null {
  if (!item || typeof item !== "object") return null;
  const workspaceId = typeof item.workspace_id === "string"
    ? item.workspace_id
    : typeof item.id === "string" ? item.id : null;
  if (!workspaceId) return null;
  const accountTenantId = item.account?.tenant_id;
  const joined = typeof accountTenantId === "string" && accountTenantId !== tenantId;
  return {
    workspace_id: workspaceId,
    name: typeof item.name === "string" ? item.name : null,
    created_at: isInstant(item.created_at) ? item.created_at : fallbackCreatedAt,
    ...(joined ? { joined: true } : {}),
  };
}
