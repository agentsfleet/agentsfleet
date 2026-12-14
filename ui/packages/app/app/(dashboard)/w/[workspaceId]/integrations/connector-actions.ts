"use server";

import { serverRows } from "./server-rows";
import { z } from "zod";
import { listMcpServers } from "@/lib/api/mcp-servers";
import { cookies } from "next/headers";
import { CONNECTOR_RETURN_COOKIE, connectorReturnPath } from "@/lib/connectors/completion";
import { withToken, type ActionResult } from "@/lib/actions/with-token";
import {
  getConnectorCatalog,
  disconnectConnector,
  startConnect,
  type ConnectorConnectStart,
} from "@/lib/api/connectors";

// A connector id is a registry provider slug. Server-action arguments arrive from
// the client untrusted, so before an id reaches the connector URL path we validate
// its SHAPE — a lowercase path segment (letters, digits, `_`, `-`, all unreserved
// URL chars) — rather than checking it against a hand-maintained allowlist that
// would just duplicate the registry. The `-` matters: a future hyphenated id
// (`ms-teams`, `google-drive`) must connect with zero app changes, and hyphen
// can't enable path traversal. The backend is the authority on which providers
// exist (it 404s an unknown one); this guard's only job is to keep a tampered
// argument from smuggling `/`, `..`, or `%` into the path.
const PROVIDER_ID_PATTERN = /^[a-z][a-z0-9_-]*$/;
const UNKNOWN_PROVIDER = "Unknown connector provider";

function providerIsValid(provider: string): boolean {
  return PROVIDER_ID_PATTERN.test(provider);
}

// Initiates a browser-OAuth / app-install connector connect (redirect round-trip).
// Returns the provider authorize/install URL the client redirects to; the round
// trip finishes at the backend callback, which writes the vault handle the broker
// mints from. No token or secret passes through here.
export async function startConnectAction(
  provider: string,
  workspaceId: string,
): Promise<ActionResult<ConnectorConnectStart>> {
  if (!providerIsValid(provider)) {
    return { ok: false, error: UNKNOWN_PROVIDER };
  }
  return withToken(async (token) => {
    const result = await startConnect(provider, workspaceId, token);
    const destination = connectorReturnPath(`/w/${workspaceId}/integrations`);
    if (destination) {
      (await cookies()).set(`${CONNECTOR_RETURN_COOKIE}${provider}`, destination, {
        httpOnly: true, secure: process.env.NODE_ENV === "production", sameSite: "lax",
        path: "/",
      });
    }
    return result;
  });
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
