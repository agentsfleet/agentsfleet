import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import type { McpServer } from "@/lib/api/mcp-servers";

/** One line of the MCP list: an app to sign in to, a server, or an app and the server it is reached through. */
type ServerRow = {app: ConnectorCatalogEntry; server?: undefined} | {app?: ConnectorCatalogEntry; server: McpServer};

// Keep one directory row for a manually configured provider until OAuth is connected.
export function serverRows(hosted: ConnectorCatalogEntry[], servers: McpServer[]): ServerRow[] {
  const hostedIds = new Set(hosted.map(app => app.id));
  const managed = new Map(
    servers
      .filter(server => hostedIds.has(server.slug))
      .map(server => [server.slug, server]),
  );
  const manual = new Map<string, ConnectorCatalogEntry>();
  const rows = hosted.flatMap((app): ServerRow[] => {
    const server = managed.get(app.id);
    if (app.connected && server) return [{app, server}];
    if (!app.connected && app.mcp?.token) {
      const stand = servers.find(
        row => row.endpoint_url === app.mcp?.resource && row.has_token && row.slug !== app.id,
      );
      if (stand) {
        manual.set(stand.id, app);
        return [];
      }
    }
    return [{app}];
  });
  const reserved = new Set(hosted.map(app => managed.get(app.id)));
  const custom = servers.filter(server => !reserved.has(server));
  return [...rows, ...custom.map(server => ({server, app: manual.get(server.id)}))];
}
