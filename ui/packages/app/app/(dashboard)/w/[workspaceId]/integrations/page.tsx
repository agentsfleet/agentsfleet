import { requireCredential } from "@/lib/auth/credential";
import { getConnectorCatalog } from "@/lib/api/connectors";
import { ApiError } from "@/lib/api/errors";
import { listMcpServers } from "@/lib/api/mcp-servers";
import { listSecrets } from "@/lib/api/secrets";
import { ConnectorStatus } from "./components/connector-status";
import { McpServersSection } from "./components/McpServersSection";

export const dynamic = "force-dynamic";

export default async function IntegrationsPage({ params }: {params: Promise<{ workspaceId: string }>}) {
  const { workspaceId } = await params;
  const token = await requireCredential();
  const [catalogResult, servers, secrets] = await Promise.allSettled([
    getConnectorCatalog(workspaceId, token),
    listMcpServers(workspaceId, token),
    listSecrets(workspaceId, token),
  ]);
  const initialCatalog = catalogResult.status === "fulfilled" ? catalogResult.value : [];
  const initialCatalogError = catalogResult.status === "rejected"
    ? catalogResult.reason instanceof ApiError
      ? { code: catalogResult.reason.code, status: catalogResult.reason.status }
      : { code: "UZ-UNKNOWN", status: null }
    : null;
  return <div className="grid gap-xl"><ConnectorStatus workspaceId={workspaceId}
    initialCatalog={initialCatalog} initialCatalogError={initialCatalogError}
    mcp={hosted =>
    <McpServersSection hosted={hosted} key={workspaceId} workspace={workspaceId}
      servers={servers.status === "fulfilled" ? servers.value.items : null}
      secrets={secrets.status === "fulfilled" ? secrets.value.secrets.filter(secret => secret.kind === "custom_secret").map(secret => secret.name) : null} />} /></div>;
}
