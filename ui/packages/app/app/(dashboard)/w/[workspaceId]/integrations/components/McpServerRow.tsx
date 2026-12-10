"use client";

import { Button, ConfirmDialog, SwitchIndicator } from "@agentsfleet/design-system";
import { PencilSimpleIcon, PlugsConnectedIcon, TrashIcon } from "@phosphor-icons/react/ssr";
import { useOptimistic, useState, useTransition } from "react";
import { useRouter } from "next/navigation";
import type { McpServer } from "@/lib/api/mcp-servers";
import { editMcpServer, removeMcpServer, testMcpServer } from "../mcp-actions";
import { failure } from "./mcp-errors";

export function McpServerRow({server, workspace, edit, update, remove, actionId}: {actionId: string; server: McpServer; workspace: string; edit: () => void;
  update: (server: McpServer) => void; remove: () => void}) {
  const router = useRouter();
  const [pending, start] = useTransition();
  const [operation, setOperation] = useState<"toggle" | "probe">("toggle");
  const [enabled, toggle] = useOptimistic(server.enabled);
  const [error, setError] = useState("");
  const [deleting, setDeleting] = useState(false);
  const status = server.last_probe_error ? "Connection failed" : server.last_probed_at ? "Connected" : "Not connected";
  function run(action: "toggle" | "probe") {
    if (pending) return;
    setOperation(action);
    start(async () => {
      setError("");
      try {
        if (action === "toggle") {
          toggle(!server.enabled);
          const result = await editMcpServer(workspace, server.id, server.etag, {enabled: !server.enabled});
          if (result.ok) update(result.data); else setError(failure(result));
        } else {
          const result = await testMcpServer(workspace, server.id);
          if (!result.ok) setError(failure(result));
          else if (!result.data.connected) setError("Connection failed.");
        }
      } catch { setError("Request interrupted. Check the server and retry."); }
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
      <div className="flex flex-wrap items-center gap-xs max-summary:grid max-summary:w-full max-summary:grid-cols-[minmax(0,1fr)_2.75rem] max-summary:justify-items-start">
        <Button variant="ghost" role="switch" aria-checked={enabled} aria-label={`Enable ${server.display_name}`} aria-disabled={pending}
          className="gap-sm px-sm" onClick={() => run("toggle")}><SwitchIndicator checked={enabled} />{enabled ? "Enabled" : "Disabled"}</Button>
        <Button id={actionId + "-edit"} variant="ghost" size="icon" aria-label={`Edit ${server.display_name}`} title={`Edit ${server.display_name}`}
          disabled={pending} onClick={edit}><PencilSimpleIcon aria-hidden="true" /></Button>
        <Button id={actionId} variant="outline" aria-disabled={pending} onClick={() => run("probe")}>
          {pending && operation === "probe" ? "Testing…" : server.last_probe_error ? "Retry" : "Test connection"}</Button>
        <Button variant="ghost" size="icon" aria-label={`Delete ${server.display_name}`} title={`Delete ${server.display_name}`}
          disabled={pending} onClick={() => {setError(""); setDeleting(true);}}><TrashIcon aria-hidden="true" /></Button>
      </div>
    </div>
    {error && !deleting && <p role="alert" className="mt-md text-label text-destructive">{error}</p>}
    <ConfirmDialog open={deleting} onOpenChange={setDeleting} title="Delete MCP server?" description={`Remove ${server.display_name} from this workspace?`}
      intent="destructive" confirmLabel="Delete server" errorMessage={error} onError={() => setError("Couldn’t delete the server.")}
      onConfirm={async () => {const result = await removeMcpServer(workspace, server.id);
        if (!result.ok) {setError(failure(result)); return;} remove(); router.refresh();}} />
  </li>;
}
