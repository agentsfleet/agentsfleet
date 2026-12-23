import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import type { McpServer } from "@/lib/api/mcp-servers";

type ServerRow = {entry: ConnectorCatalogEntry} | {server: McpServer; provider?: string};

// The catalog owns a hosted slot even if a disconnected server record still exists.
// Search and the settings list must point at the same row.
export function serverRows(hosted: ConnectorCatalogEntry[], servers: McpServer[]): ServerRow[] {
  const managed = new Map(servers.filter(server => server.slug === server.secret_name).map(server => [server.slug, server]));
  const rows = hosted.map(entry => {
    const server = managed.get(entry.id);
    return entry.connected && server ? {server, provider: entry.id} : {entry};
  });
  const reserved = new Set(hosted.map(entry => managed.get(entry.id)));
  const custom = servers.filter(server => !reserved.has(server));
  return [...rows, ...custom.map(server => ({server}))];
}
