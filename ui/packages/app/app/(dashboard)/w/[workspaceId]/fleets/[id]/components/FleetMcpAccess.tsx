import FleetListSectionsDynamic from "@/components/domain/fleet/FleetListSectionsDynamic";
import { ArrowUpRightIcon, PlugsConnectedIcon } from "@phosphor-icons/react/ssr";
import { SUMMARY_ICON, SUMMARY_ROW } from "@/components/domain/shared/summary/summary-row";
import Link from "next/link";
import { listMcpServers } from "@/lib/api/mcp-servers";
import { requireCredential } from "@/lib/auth/credential";
import { workspacePath } from "@/lib/workspace-routes";

export async function FleetMcpAccess({workspace}: {workspace: string}) {
  const token = await requireCredential();
  const response = await listMcpServers(workspace, token).catch(() => null);
  if (!response) return <FleetListSectionsDynamic workspace={workspace} mcpAccess={<p className="text-label text-muted-foreground">MCP connections unavailable.</p>} />;
  const enabled = response.items.filter(server => server.enabled);
  if (!enabled.length) return <FleetListSectionsDynamic workspace={workspace} />;
  return <FleetListSectionsDynamic workspace={workspace} mcpAccess={<>
    <ul aria-label="Workspace MCP connections" className="text-label leading-label">
      {enabled.map(server => <li key={server.id} className={`${SUMMARY_ROW} min-h-9 pointer-coarse:min-h-11`}>
        <PlugsConnectedIcon className={SUMMARY_ICON} aria-hidden="true" />
        <span className="min-w-0 flex-1 wrap-anywhere font-medium">{server.display_name}</span>
        <small className="w-8 shrink-0 rounded-[5px] border border-border py-px text-center text-[10px] font-bold leading-eyebrow tracking-[.025em] text-muted-foreground pointer-coarse:w-11">MCP</small>
      </li>)}
    </ul>
    <Link className="ml-6 flex w-fit min-h-9 items-center gap-1.5 text-eyebrow text-pulse hover:underline pointer-coarse:min-h-11"
      href={workspacePath(workspace,"integrations")}>Manage in Apps &amp; tools<ArrowUpRightIcon size={14} aria-hidden="true" /></Link>
  </>} />;
}
