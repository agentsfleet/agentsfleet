import { requireCredential } from "@/lib/auth/credential";
import { listMcpServers } from "@/lib/api/mcp-servers";
import { listSecrets } from "@/lib/api/secrets";
import { ConnectorStatus } from "./components/connector-status";
import { McpServersSection } from "./components/McpServersSection";

export const dynamic = "force-dynamic";

export default async function IntegrationsPage({ params }: {params: Promise<{ workspaceId: string }>}) {
  const { workspaceId } = await params;
  const token = await requireCredential();
  const [servers, secrets] = await Promise.allSettled([listMcpServers(workspaceId, token), listSecrets(workspaceId, token)]);
  return <div className="grid gap-xl"><ConnectorStatus workspaceId={workspaceId} mcp={hosted =>
    <McpServersSection hosted={hosted} key={workspaceId} workspace={workspaceId}
      servers={servers.status === "fulfilled" ? servers.value.items : null}
      secrets={secrets.status === "fulfilled" ? secrets.value.secrets.filter(secret => secret.kind === "custom_secret").map(secret => secret.name) : null} />} /></div>;
}
