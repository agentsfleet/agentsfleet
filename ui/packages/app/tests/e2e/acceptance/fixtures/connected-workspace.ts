/**
 * The workspace a journey needing a connected app or remote MCP server runs in.
 *
 * A connection is one workspace's, and no fixture can make one: it ends on the
 * provider's own consent screen. The fixture person is a member of the
 * workspace that holds the connected apps, which need not be their own, so a
 * journey probes their workspaces concurrently (bounded) and picks the first
 * match.
 */
import type { FixtureKey } from "./constants";
import { z } from "zod";
import { clientFor } from "./api-client";
import { listWorkspaces } from "./seed";

/** An app by its catalogue id, and the provider's name a failure sentence uses. */
export interface AppDescriptor {
  readonly id: string;
  readonly provider: string;
}

const AppCatalogueSchema = z.array(
  z.object({ id: z.string(), configured: z.boolean(), connected: z.boolean() }),
);

const McpServerListSchema = z.object({
  items: z.array(z.object({ id: z.string(), slug: z.string(), enabled: z.boolean() })),
});

const PROBE_CONCURRENCY = 4;

/** The first of `key`'s workspaces whose app catalogue shows `app` configured and connected. */
export async function connectedWorkspaceId(key: FixtureKey, app: AppDescriptor): Promise<string> {
  const workspaces = await listWorkspaces(key);
  const found = await firstMatchingWorkspace(workspaces, (workspaceId) =>
    workspaceHasConnectedApp(key, workspaceId, app.id),
  );
  if (found !== null) return found;
  throw new Error(
    `No workspace of the fixture person has configured and connected ${app.provider}. ` +
      `A person connects ${app.provider} once from Apps & tools in a workspace the fixture person belongs to.`,
  );
}

/** Whether `appId` is both platform-configured and workspace-connected in `workspaceId`. */
export async function workspaceHasConnectedApp(
  key: FixtureKey,
  workspaceId: string,
  appId: string,
): Promise<boolean> {
  const catalogue = AppCatalogueSchema.parse(
    await clientFor(key).get<unknown>(`/v1/tenants/me/apps?workspace_id=${workspaceId}`),
  );
  return catalogue.some((row) => row.id === appId && row.configured && row.connected);
}

/** The first of `key`'s workspaces with at least one enabled MCP server, or null when none exist. */
export async function findWorkspaceWithEnabledMcp(
  key: FixtureKey,
): Promise<{ readonly workspaceId: string; readonly slug: string } | null> {
  const workspaces = await listWorkspaces(key);
  for (let offset = 0; offset < workspaces.length; offset += PROBE_CONCURRENCY) {
    const slice = workspaces.slice(offset, offset + PROBE_CONCURRENCY);
    const hits = await Promise.all(
      slice.map(async (workspace) => {
        const listed = McpServerListSchema.parse(
          await clientFor(key).get<unknown>(`/v1/tenants/me/mcp-servers?workspace_id=${workspace.id}`),
        );
        const enabled = listed.items.find((server) => server.enabled);
        return enabled ? { workspaceId: workspace.id, slug: enabled.slug } : null;
      }),
    );
    const match = hits.find((hit) => hit !== null);
    if (match) return match;
  }
  return null;
}

async function firstMatchingWorkspace(
  workspaces: readonly { readonly id: string }[],
  matches: (workspaceId: string) => Promise<boolean>,
): Promise<string | null> {
  for (let offset = 0; offset < workspaces.length; offset += PROBE_CONCURRENCY) {
    const slice = workspaces.slice(offset, offset + PROBE_CONCURRENCY);
    const hits = await Promise.all(
      slice.map(async (workspace) => ((await matches(workspace.id)) ? workspace.id : null)),
    );
    const match = hits.find((hit) => hit !== null);
    if (match) return match;
  }
  return null;
}
