"use client";

import type { ActionResult } from "@/lib/actions/with-token";
import type { McpServer } from "@/lib/api/mcp-servers";
import { ServiceMark, Button, ConfirmDialog } from "@agentsfleet/design-system";
import { PencilSimpleIcon, TrashIcon } from "@phosphor-icons/react/ssr";
import { useState, useTransition } from "react";
import { useRouter } from "next/navigation";
import { directRequestOrAction, directVoidOrAction, isPlainObject, parseDirectProblem } from "@/lib/auth/browser-api";
import { removeMcpServer, testMcpServer } from "../mcp-actions";
import { disconnectConnectorAction } from "../connector-actions";
import { failure } from "./mcp-errors";

export function probeMcpDirectOrAction(
  workspaceId: string,
  serverId: string,
  fallback: () => Promise<ActionResult<{ connected: boolean }>>,
): Promise<ActionResult<{ connected: boolean }>> {
  const path = `/v1/workspaces/${encodeURIComponent(workspaceId)}/mcp-servers/${encodeURIComponent(serverId)}/probe`;
  return directRequestOrAction(path, { method: "POST" }, fallback, async (res) => {
    if (!res.ok) return parseDirectProblem(res);
    const raw: unknown = await res.json().catch(() => null);
    const connected = isPlainObject(raw) && raw.ok === true;
    return { ok: true, data: { connected } };
  });
}

export function McpServerRow({server, workspace, edit, provider, remove, actionId}: {actionId: string; server: McpServer; workspace: string; edit: () => void;
  provider?: string; remove: () => void}) {
  const router = useRouter();
  const [pending, start] = useTransition();
  const [tested, setTested] = useState<{revision: string; error: string} | null>(null);
  const [deleteError, setDeleteError] = useState("");
  const [deleting, setDeleting] = useState(false);
  // A probe updates its timestamp and error without bumping the settings ETag.
  const revision = JSON.stringify([server.etag, server.last_probed_at, server.last_probe_error]);
  const current = tested?.revision === revision ? tested : null;
  const probeError = current ? current.error : server.last_probe_error
    ? failure({ok: false, error: "", errorCode: "UZ-MCP-005"}) : "";
  const status = probeError ? "Connection failed" : current || provider || server.last_probed_at ? "Connected" : "Not connected";
  function probe() {
    if (pending) return;
    start(async () => {
      try {
        const result = await probeMcpDirectOrAction(workspace, server.id, () => testMcpServer(workspace, server.id));
        setTested({revision, error: result.ok ? result.data.connected ? "" : "Connection failed." : failure(result)});
      } catch {
        setTested({revision, error: "Request interrupted. Check the server and retry."});
      }
      router.refresh();
    });
  }
  return <li id={`server-${server.id}`} tabIndex={-1} aria-label={server.display_name} className="target:ring-2 target:ring-pulse p-xl">
    <div className="flex flex-wrap items-center gap-lg">
      <div className="flex min-w-0 grow basis-48 items-center gap-md">
        <ServiceMark service={server.slug} />
        <div className="min-w-0"><strong className="wrap-anywhere text-label">{server.display_name}</strong>
          <p aria-live="polite" className="mt-xs text-label text-muted-foreground">{status}</p>
          <span className="text-eyebrow text-text-dim">{server.enabled ? "All fleets" : "Disabled for fleets"}</span></div>
      </div>
      <div className="flex flex-wrap items-center gap-xs">
        <Button id={actionId + "-edit"} variant="ghost" size="icon" aria-label={`Edit ${server.display_name}`} title={`Edit ${server.display_name}`}
          disabled={pending} onClick={edit}><PencilSimpleIcon aria-hidden="true" /></Button>
        <Button id={actionId} variant="outline" aria-disabled={pending} onClick={probe}>{pending ? "Testing…" : "Test connection"}</Button>
        <Button variant="ghost" size="icon" aria-label={`Delete ${server.display_name}`} title={`Delete ${server.display_name}`}
          disabled={pending} onClick={() => {setDeleteError(""); setDeleting(true);}}><TrashIcon aria-hidden="true" /></Button>
      </div>
    </div>
    {probeError && !deleting && <p role="alert" className="mt-md text-label text-destructive">{probeError}</p>}
    <ConfirmDialog open={deleting} onOpenChange={setDeleting} title="Delete MCP server?" description={`Remove ${server.display_name} from this workspace?`}
      intent="destructive" confirmLabel="Delete server" errorMessage={deleteError} onError={() => setDeleteError("Couldn’t delete the server.")}
      onConfirm={async () => {
        const result = await deleteMcpOrConnectorDirectOrAction(workspace, server.id, provider);
        if (!result.ok) {setDeleteError(failure(result)); return;} remove(); router.refresh();}} />
  </li>;
}

function deleteMcpOrConnectorDirectOrAction(workspace: string, serverId: string, provider?: string) {
  return provider
    ? directVoidOrAction(
        `/v1/workspaces/${encodeURIComponent(workspace)}/connectors/${encodeURIComponent(provider)}`,
        { method: "DELETE" },
        () => disconnectConnectorAction(provider, workspace),
      )
    : directVoidOrAction(
        `/v1/workspaces/${encodeURIComponent(workspace)}/mcp-servers/${encodeURIComponent(serverId)}`,
        { method: "DELETE" },
        () => removeMcpServer(workspace, serverId),
      );
}
