import { requireCredential } from "@/lib/auth/credential";
import { getConnectorCatalog, type ConnectorCatalogEntry } from "@/lib/api/connectors";
import { ApiError } from "@/lib/api/errors";
import { listMcpServers, type McpServer } from "@/lib/api/mcp-servers";
import { Suspense } from "react";
import { ConnectorsUnavailable } from "./components/ConnectorsUnavailable";
import IntegrationsConnectors from "./components/IntegrationsConnectors";
import { McpServersSection } from "./components/McpServersSection";

export const dynamic = "force-dynamic";

export default async function AppsSettingsPage() {
  const token = await requireCredential();
  const servers = listMcpServers(token).then(result => result.items, () => null);
  const {catalog, error} = await getConnectorCatalog(token).then(
    catalog => ({catalog, error: null}),
    (cause: unknown) => ({catalog: [], error: cause instanceof ApiError
      ? {code: cause.code, status: cause.status}
      : {code: "UZ-UNKNOWN", status: null}}),
  );
  const apps = catalog.filter(entry => !entry.mcp);
  return <div className="grid gap-xl">
    <IntegrationsConnectors catalog={apps}
      unavailable={error ? <ConnectorsUnavailable error={error} /> : undefined} />
    <Suspense fallback={<output id="mcp-servers" tabIndex={-1} className="text-label text-muted-foreground">Loading MCP servers…</output>}>
      <Tools hosted={catalog.filter(entry => entry.mcp)} servers={servers} />
    </Suspense>
  </div>;
}

async function Tools({hosted, servers}: {
  hosted: ConnectorCatalogEntry[]; servers: Promise<McpServer[] | null>;
}) {
  return <McpServersSection hosted={hosted} servers={await servers} />;
}
