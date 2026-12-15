"use server";

import { serverRows } from "./server-rows";
import { z } from "zod";
import { listMcpServers } from "@/lib/api/mcp-servers";
import { withToken, type ActionResult } from "@/lib/actions/with-token";
import {
  getConnectorCatalog,
  disconnectConnector,
} from "@/lib/api/connectors";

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
  workspaceId: string,
): Promise<ActionResult<void>> {
  if (!providerIsValid(provider)) {
    return { ok: false, error: UNKNOWN_PROVIDER };
  }
  return withToken((t) => disconnectConnector(provider, workspaceId, t));
}

// Return navigation labels only. Never put connection identities, endpoints or secrets in search.
export async function serviceDestinations(workspace: string) {
  if (!z.uuid().safeParse(workspace).success) return [];
  const result = await withToken(async token => {
    const [catalog, servers] = await Promise.all([getConnectorCatalog(workspace, token), listMcpServers(workspace, token)]);
    const apps = catalog.filter(entry => !entry.id.endsWith("-mcp"))
      .map(entry => ({id: "app-" + entry.id, name: entry.display_name, detail: "App"}));
    const hosted = catalog.filter(entry => entry.id.endsWith("-mcp"));
    const tools = serverRows(hosted, servers.items).map(item => "entry" in item
      ? {id: "app-" + item.entry.id, name: item.entry.display_name, detail: "Hosted MCP server"}
      : {id: "server-" + item.server.id, name: item.server.display_name, detail: item.server.enabled ? "MCP server" : "Disabled server"});
    return [...apps, ...tools];
  });
  return result.ok ? result.data : [];
}
