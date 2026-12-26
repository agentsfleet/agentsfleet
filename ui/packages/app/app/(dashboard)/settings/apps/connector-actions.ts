"use server";

import { z } from "zod";
import { listMcpServers } from "@/lib/api/mcp-servers";
import { withToken, type ActionResult } from "@/lib/actions/with-token";
import {
  getConnectorCatalog,
  disconnectConnector,
} from "@/lib/api/connectors";
import { serverRows } from "./server-rows";

// A connector id is a registry provider slug. Server-action arguments arrive from
// the client untrusted, so before an id reaches the connector URL path we validate
// its SHAPE — a lowercase path segment (letters, digits, `_`, `-`, all unreserved
// URL chars) — rather than checking it against a hand-maintained allowlist that
// would just duplicate the registry.
const PROVIDER_ID_PATTERN = /^[a-z][a-z0-9_-]*$/;
const UNKNOWN_PROVIDER = "Unknown connector provider";

function providerIsValid(provider: string): boolean {
  return PROVIDER_ID_PATTERN.test(provider);
}

export async function disconnectConnectorAction(
  provider: string,
  workspaceId?: string | null,
): Promise<ActionResult<void>> {
  if (!providerIsValid(provider)) {
    return { ok: false, error: UNKNOWN_PROVIDER };
  }
  const safeWorkspace = workspaceId && z.uuidv7().safeParse(workspaceId).success ? workspaceId : undefined;
  return withToken((t) => disconnectConnector(provider, t, safeWorkspace));
}

// Return navigation labels only. Never put connection identities, endpoints or secrets in search.
export async function serviceDestinations(workspace?: string | null) {
  if (workspace && !z.uuidv7().safeParse(workspace).success) return [];
  const safeWorkspace = workspace || undefined;
  const result = await withToken(async token => {
    const [catalog, servers] = await Promise.all([
      getConnectorCatalog(token, safeWorkspace),
      listMcpServers(token, safeWorkspace),
    ]);
    const apps = catalog.filter(entry => !entry.mcp)
      .map(entry => ({id: "app-" + entry.id, name: entry.display_name, detail: "App"}));
    const hosted = catalog.filter(entry => entry.mcp);
    const tools = serverRows(hosted, servers.items).map(({app, server}) => server
      ? {id: "server-" + server.id, name: server.display_name, detail: server.enabled ? "MCP server" : "Disabled server"}
      : {id: "app-" + app.id, name: app.display_name, detail: "Hosted MCP server"});
    return [...apps, ...tools];
  });
  return result.ok ? result.data : [];
}
