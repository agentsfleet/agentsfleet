import { requireCredential } from "@/lib/auth/credential";
import { getConnectorCatalog } from "@/lib/api/connectors";
import { ApiError } from "@/lib/api/errors";
import { listMcpServers } from "@/lib/api/mcp-servers";
import { listSecrets } from "@/lib/api/secrets";
import { Suspense } from "react";
import IntegrationsConnectors from "./components/IntegrationsConnectors";
import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import { McpServersSection } from "./components/McpServersSection";

export const dynamic = "force-dynamic";

export default async function IntegrationsPage({ params }: {params: Promise<{ workspaceId: string }>}) {
  const { workspaceId } = await params;
  const token = await requireCredential();
  // Start all three reads together. An app returning from provider consent
  // can show its saved connection while the unrelated server settings load.
  const tools = readTools(workspaceId, token);
  const {catalog, error} = await getConnectorCatalog(workspaceId, token).then(
    catalog => ({catalog, error: null}),
    (cause: unknown) => ({catalog: [], error: cause instanceof ApiError
      ? {code: cause.code, status: cause.status}
      : {code: "UZ-UNKNOWN", status: null}}),
  );
  return <div className="grid gap-xl">
    <IntegrationsConnectors workspaceId={workspaceId} catalog={catalog.filter(entry => !entry.id.endsWith("-mcp"))} catalogError={error} />
    <Suspense fallback={<output className="text-label text-muted-foreground">Loading MCP servers…</output>}>
      <Tools key={workspaceId} workspace={workspaceId} hosted={catalog.filter(entry => entry.id.endsWith("-mcp"))} tools={tools} />
    </Suspense>
  </div>;
}

function readTools(workspace: string, token: string) {
  return Promise.allSettled([listMcpServers(workspace, token), listSecrets(workspace, token)]);
}

async function Tools({workspace, hosted, tools}: {
  workspace: string; hosted: ConnectorCatalogEntry[]; tools: ReturnType<typeof readTools>;
}) {
  const [servers, secrets] = await tools;
  return <McpServersSection hosted={hosted} workspace={workspace}
    servers={servers.status === "fulfilled" ? servers.value.items : null}
    secrets={secrets.status === "fulfilled" ? secrets.value.secrets.filter(secret => secret.kind === "custom_secret").map(secret => secret.name) : null} />;
}
