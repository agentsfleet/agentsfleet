import { requireCredential } from "@/lib/auth/credential";
import { getConnectorCatalog, type ConnectorCatalogEntry } from "@/lib/api/connectors";
import { ApiError } from "@/lib/api/errors";
import { listMcpServers, type McpServer } from "@/lib/api/mcp-servers";
import { Suspense } from "react";
import { z } from "zod";
import { ConnectorsUnavailable } from "./components/ConnectorsUnavailable";
import IntegrationsConnectors from "./components/IntegrationsConnectors";
import { McpServersSection } from "./components/McpServersSection";

export const dynamic = "force-dynamic";

type Props = {
  searchParams?: Promise<{ workspace_id?: string | string[] }>;
};

export default async function AppsSettingsPage({ searchParams }: Props = {}) {
  const params = searchParams ? await searchParams : undefined;
  const rawWorkspace = params?.workspace_id;
  const parsedWorkspace =
    typeof rawWorkspace === "string" ? z.uuidv7().safeParse(rawWorkspace.trim()) : null;
  const workspace = parsedWorkspace?.success ? parsedWorkspace.data : undefined;
  const token = await requireCredential();
  const servers = (workspace ? listMcpServers(token, workspace) : listMcpServers(token)).then(result => result.items, () => null);
  const {catalog, error} = await (workspace ? getConnectorCatalog(token, workspace) : getConnectorCatalog(token)).then(
    catalog => ({catalog, error: null}),
    (cause: unknown) => ({catalog: [], error: cause instanceof ApiError
      ? {code: cause.code, status: cause.status}
      : {code: "UZ-UNKNOWN", status: null}}),
  );
  const apps = catalog.filter(entry => !entry.mcp);
  return <div className="grid gap-xl">
    <IntegrationsConnectors workspaceId={workspace} catalog={apps}
      unavailable={error ? <ConnectorsUnavailable error={error} /> : undefined} />
    <Suspense fallback={<output id="mcp-servers" tabIndex={-1} className="text-label text-muted-foreground">Loading MCP servers…</output>}>
      <Tools workspace={workspace} hosted={catalog.filter(entry => entry.mcp)} servers={servers} />
    </Suspense>
  </div>;
}

async function Tools({workspace, hosted, servers}: {
  workspace?: string; hosted: ConnectorCatalogEntry[]; servers: Promise<McpServer[] | null>;
}) {
  return <McpServersSection workspace={workspace} hosted={hosted} servers={await servers} />;
}
