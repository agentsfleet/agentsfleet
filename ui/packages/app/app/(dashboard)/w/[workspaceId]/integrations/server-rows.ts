import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import type { McpServer } from "@/lib/api/mcp-servers";

type ServerRow = {entry: ConnectorCatalogEntry} | {
  server: McpServer;
  provider?: string;
  signIn?: ConnectorCatalogEntry;
};

// Keep one directory row for a manually configured provider until OAuth is connected.
export function serverRows(hosted: ConnectorCatalogEntry[], servers: McpServer[]): ServerRow[] {
  const managed = new Map(servers.filter(server => server.slug === server.secret_name).map(server => [server.slug, server]));
  const manualSignIn = new Map<string, ConnectorCatalogEntry>();
  const rows = hosted.flatMap((entry): ServerRow[] => {
    const server = managed.get(entry.id);
    if (entry.connected && server) return [{server, provider: entry.id}];
    if (!entry.connected && entry.mcp?.token) {
      const manual = servers.find(row => row.endpoint_url === entry.mcp?.resource && row.secret_name && row.slug !== entry.id);
      if (manual) {
        if (entry.configured && !entry.mcp.retired) manualSignIn.set(manual.id, entry);
        return [];
      }
    }
    return [{entry}];
  });
  const reserved = new Set(hosted.map(entry => managed.get(entry.id)));
  const custom = servers.filter(server => !reserved.has(server));
  return [...rows, ...custom.map(server => ({server, signIn: manualSignIn.get(server.id)}))];
}
