"use client";

import { Button, ConfirmDialog } from "@agentsfleet/design-system";
import { PencilSimpleIcon, PlugsConnectedIcon, TrashIcon } from "@phosphor-icons/react/ssr";
import { useState, useTransition } from "react";
import { useRouter } from "next/navigation";
import type { McpServer } from "@/lib/api/mcp-servers";
import { removeMcpServer, testMcpServer } from "../mcp-actions";
import { disconnectConnectorAction } from "../connector-actions";
import { failure } from "./mcp-errors";

export function McpServerRow({server, workspace, edit, provider, remove, actionId}: {actionId: string; server: McpServer; workspace: string; edit: () => void;
  provider?: string; remove: () => void}) {
  const router = useRouter();
  const [pending, start] = useTransition();
  const [tested, setTested] = useState<{etag: string; connected: boolean} | null>(null);
  const [error, setError] = useState("");
  const [deleting, setDeleting] = useState(false);
  const localResult = tested?.etag === server.etag ? tested.connected : undefined;
  const failed = localResult === undefined ? Boolean(server.last_probe_error) : !localResult;
  const connected = localResult ?? (Boolean(provider) || Boolean(server.last_probed_at));
  const status = failed ? "Connection failed" : connected ? "Connected" : "Not connected";
  function probe() {
    if (pending) return;
    setError("");
    start(async () => {
      try {
        const result = await testMcpServer(workspace, server.id);
        setTested({etag: server.etag, connected: result.ok && result.data.connected});
        if (!result.ok) setError(failure(result));
        else if (!result.data.connected) setError("Connection failed.");
      } catch {
        setTested({etag: server.etag, connected: false});
        setError("Request interrupted. Check the server and retry.");
      }
      router.refresh();
    });
  }
  return <li aria-label={server.display_name} className="p-xl">
    <div className="flex flex-wrap items-center gap-lg">
      <div className="flex min-w-0 grow basis-48 items-center gap-md">
        <PlugsConnectedIcon size={20} className="shrink-0 text-muted-foreground" aria-hidden="true" />
        <div className="min-w-0"><strong className="wrap-anywhere text-label">{server.display_name}</strong>
          <p aria-live="polite" className="mt-xs text-label text-muted-foreground">{status}</p></div>
      </div>
      <div className="flex flex-wrap items-center gap-xs">
        <Button id={actionId + "-edit"} variant="ghost" size="icon" aria-label={`Edit ${server.display_name}`} title={`Edit ${server.display_name}`}
          disabled={pending} onClick={edit}><PencilSimpleIcon aria-hidden="true" /></Button>
        <Button id={actionId} variant="outline" aria-disabled={pending} onClick={probe}>
          {pending ? "Testing…" : "Test connection"}</Button>
        <Button variant="ghost" size="icon" aria-label={`Delete ${server.display_name}`} title={`Delete ${server.display_name}`}
          disabled={pending} onClick={() => {setError(""); setDeleting(true);}}><TrashIcon aria-hidden="true" /></Button>
      </div>
    </div>
    {error && !deleting && <p role="alert" className="mt-md text-label text-destructive">{error}</p>}
    <ConfirmDialog open={deleting} onOpenChange={setDeleting} title="Delete MCP server?" description={`Remove ${server.display_name} from this workspace?`}
      intent="destructive" confirmLabel="Delete server" errorMessage={error} onError={() => setError("Couldn’t delete the server.")}
      onConfirm={async () => {const result = provider ? await disconnectConnectorAction(provider, workspace) : await removeMcpServer(workspace, server.id);
        if (!result.ok) {setError(failure(result)); return;} remove(); router.refresh();}} />
  </li>;
}
