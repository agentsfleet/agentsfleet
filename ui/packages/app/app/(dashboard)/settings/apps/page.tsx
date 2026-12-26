import { listTenantWorkspacesCached } from "@/lib/workspace";
import { requireCredential } from "@/lib/auth/credential";
import { getConnectorCatalog, type ConnectorCatalogEntry } from "@/lib/api/connectors";
import { ApiError } from "@/lib/api/errors";
import { listMcpServers, type McpServer } from "@/lib/api/mcp-servers";
import { Suspense } from "react";
import { workspaceScope } from "@/lib/connectors/workspace";
import { ConnectorsUnavailable } from "./components/ConnectorsUnavailable";
import IntegrationsConnectors from "./components/IntegrationsConnectors";
import { McpServersSection } from "./components/McpServersSection";

export const dynamic = "force-dynamic";

type Props = {
  searchParams?: Promise<{ workspace_id?: string | string[] }>;
};

export default async function AppsSettingsPage({ searchParams }: Props = {}) {
  const params = searchParams ? await searchParams : undefined;
  const token = await requireCredential();
  const scope = workspaceScope(params?.workspace_id);
  if (!scope.ok) return <p role="alert" className="text-label text-destructive">{scope.error}</p>;
  const workspace = scope.data;
  // The shell already reads this list. A workspace can belong to a different
  // account from the caller's default, even in the same browser session.
  const account = listTenantWorkspacesCached(token).then(list => list.items.find(item =>
    workspace ? item.id === workspace : item.account.tenant_id === list.tenant_id)?.account, () => undefined);
  const servers = (workspace ? listMcpServers(token, workspace) : listMcpServers(token)).then(result => result.items, () => null);
  const {catalog, error} = await (workspace ? getConnectorCatalog(token, workspace) : getConnectorCatalog(token)).then(
    catalog => ({catalog, error: null}),
    (cause: unknown) => ({catalog: [], error: cause instanceof ApiError
      ? {code: cause.code, status: cause.status}
      : {code: "UZ-UNKNOWN", status: null}}),
  );
  const apps = catalog.filter(entry => !entry.mcp);
  const owner = await account;
  return <div key={workspace ?? owner?.tenant_id} className="grid gap-xl">
    <IntegrationsConnectors workspaceId={workspace} organization={owner?.owner_name} catalog={apps}
      unavailable={error ? <ConnectorsUnavailable error={error} /> : undefined} />
    <Suspense fallback={<output id="mcp-servers" tabIndex={-1} className="text-label text-muted-foreground">Loading MCP servers…</output>}>
      <Tools workspace={workspace} organization={owner?.owner_name} hosted={catalog.filter(entry => entry.mcp)} servers={servers} />
    </Suspense>
  </div>;
}

async function Tools({workspace, organization, hosted, servers}: {
  workspace?: string; organization?: string; hosted: ConnectorCatalogEntry[]; servers: Promise<McpServer[] | null>;
}) {
  return <McpServersSection workspace={workspace} organization={organization} hosted={hosted} servers={await servers} />;
}
