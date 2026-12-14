import { FleetListSections } from "@/components/domain/fleet/FleetListSections";
import Link from "next/link";
import { listMcpServers } from "@/lib/api/mcp-servers";
import { requireCredential } from "@/lib/auth/credential";
import { workspacePath } from "@/lib/workspace-routes";

export async function FleetMcpAccess({workspace}: {workspace: string}) {
  const token = await requireCredential();
  const response = await listMcpServers(workspace, token).catch(() => null);
  if (!response) return <FleetListSections mcpAccess={<p className="text-label text-muted-foreground">MCP connections unavailable.</p>} />;
  const enabled = response.items.filter(server => server.enabled);
  if (!enabled.length) return <FleetListSections />;
  return <FleetListSections mcpAccess={<div className="space-y-sm"><ul aria-label="Workspace MCP connections">{enabled.map(server =>
    <li key={server.id} className="flex items-center justify-between gap-sm py-xs text-label"><span>{server.display_name}</span><small>MCP</small></li>)}</ul>
    <Link className="text-label text-pulse hover:underline" href={workspacePath(workspace,"integrations")}>Manage in Apps &amp; tools</Link></div>} />;
}
