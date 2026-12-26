"use client";

import { workspaceScope } from "@/lib/connectors/workspace";
import type { ActionResult } from "@/lib/actions/with-token";
import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import type { McpServer } from "@/lib/api/mcp-servers";
import { ServiceMark, ServiceStatus, Button, ConfirmDialog } from "@agentsfleet/design-system";
import { useState, useTransition } from "react";
import { useRouter } from "next/navigation";
import { directRequestOrAction, directVoidOrAction, isPlainObject, parseDirectProblem } from "@/lib/auth/browser-api";
import { removeMcpServer, testMcpServer } from "../mcp-actions";
import { AppDescription, disconnectApp, useReturningAppFocus } from "./connector-rows";
import { useDirectory } from "./IntegrationsConnectors";
import { HostedSignIn } from "./HostedMcpConnection";
import { failure } from "./mcp-errors";

export function probeMcpDirectOrAction(
  serverId: string,
  fallback: () => Promise<ActionResult<{ connected: boolean }>>,
  workspaceId?: string,
): Promise<ActionResult<{ connected: boolean }>> {
  const scope = workspaceScope(workspaceId);
  if (!scope.ok) return Promise.resolve(scope);
  const suffix = scope.query;
  const path = `/v1/tenants/me/mcp-servers/${encodeURIComponent(serverId)}/probe${suffix}`;
  return directRequestOrAction(path, { method: "POST" }, fallback, async (res) => {
    if (!res.ok) return parseDirectProblem(res);
    const raw: unknown = await res.json().catch(() => null);
    const connected = isPlainObject(raw) && raw.ok === true;
    return { ok: true, data: { connected } };
  });
}

function useProbe(server: McpServer, workspace?: string) {
  const [pending, start] = useTransition();
  const [tested, setTested] = useState<{revision: string; error: string} | null>(null);
  // A probe updates its timestamp and error without bumping the settings ETag.
  const revision = JSON.stringify([server.etag, server.last_probed_at, server.last_probe_error]);
  const current = tested?.revision === revision ? tested : null;
  const probeError = current ? current.error : server.last_probe_error
    ? failure({ok: false, error: "", errorCode: "UZ-MCP-005"}) : "";
  function probe() {
    if (pending) return;
    start(async () => {
      try {
        const result = await probeMcpDirectOrAction(
          server.id,
          () => testMcpServer(server.id, workspace),
          workspace,
        );
        setTested({revision, error: result.ok ? result.data.connected ? "" : "Connection failed." : failure(result)});
      } catch {
        setTested({revision, error: "Request interrupted. Check the server and retry."});
      }
      // The probe result is already authoritative for this revision.
    });
  }
  return {pending, probe, probeError, tested: !!current || !!server.last_probed_at};
}

export function McpServerRow({server, app, workspace, organization, edit, remove, actionId, hidden}: {organization?: string; hidden?: boolean; actionId: string; server: McpServer; workspace?: string; edit: () => void;
  app?: ConnectorCatalogEntry; remove: () => void}) {
  const router = useRouter();
  const focusReturningApp = useReturningAppFocus();
  const {icons} = useDirectory();
  // Signed in to the app itself, rather than reached with a key someone pasted.
  const managed = Boolean(app?.connected);
  const [deleteError, setDeleteError] = useState("");
  const [deleting, setDeleting] = useState(false);
  const {pending, probe, probeError, tested} = useProbe(server, workspace);
  const status = probeError ? "Connection failed" : tested || managed ? "Connected" : "Not tested";
  return <li hidden={hidden} id={`server-${server.id}`} tabIndex={-1} aria-label={server.display_name} className="ring-inset target:ring-2 target:ring-pulse px-xl py-md hover:bg-muted focus-within:bg-muted">
    <div ref={focusReturningApp} id={app && `app-${app.id}`} tabIndex={app && -1} className="flex scroll-mt-lg flex-wrap items-center gap-lg">
      <div className="flex min-w-0 grow basis-48 items-center gap-md">
        <ServiceMark service={server.slug} state={probeError ? "failed" : undefined} />
        <div className="min-w-0"><strong className="wrap-anywhere text-description font-bold">{server.display_name}</strong>
          {app && <AppDescription>{app.description}</AppDescription>}
          <ServiceStatus tone={probeError ? "error" : status === "Connected" ? "success" : "neutral"}>{status}</ServiceStatus>
          <span className="text-eyebrow text-text-dim">{server.enabled ? "All fleets" : "Disabled for fleets"}</span></div>
      </div>
      <div className="flex flex-wrap items-center gap-xs">
        {app && !managed && app.configured && <HostedSignIn workspace={workspace} provider={app.id} label={`Sign in to ${app.display_name}`} />}
        <Button id={actionId + "-edit"} variant={managed ? "outline" : "ghost"} size={managed ? "default" : "icon"} aria-label={`${managed ? "Manage" : "Edit"} ${server.display_name}`}
          disabled={pending} onClick={edit}>{managed ? "Manage" : icons.edit}</Button>
        <Button id={actionId} variant="outline" aria-disabled={pending} onClick={probe}>{pending ? "Testing…" : "Test connection"}</Button>
        <Button variant="ghost" size="icon" aria-label={`${managed ? "Disconnect" : "Delete"} ${server.display_name}`} title={managed ? "Disconnect" : "Delete"}
          disabled={pending} onClick={() => {setDeleteError(""); setDeleting(true);}}>{icons.remove}</Button>
      </div>
    </div>
    {probeError && !deleting && <p role="alert" className="mt-md text-label text-destructive">{probeError}</p>}
    <ConfirmDialog
      open={deleting}
      onOpenChange={setDeleting}
      title={managed ? "Disconnect MCP server?" : "Delete MCP server?"}
      description={`Remove ${server.display_name} and its tools from ${organization ? organization + "’s" : "your"} organization. Fleets in all workspaces lose access on their next run.`}
      intent="destructive"
      confirmLabel={managed ? "Disconnect" : "Delete server"}
      errorMessage={deleteError}
      onError={() => setDeleteError("Couldn’t delete the server.")}
      onConfirm={async () => {
        const result = await (managed && app ? disconnectApp(app.id, workspace) : deleteServer(server.id, workspace));
        if (!result.ok) {setDeleteError(failure(result)); return;} remove(); router.refresh();
      }}
    />
  </li>;
}

function deleteServer(serverId: string, workspace?: string) {
  const scope = workspaceScope(workspace);
  if (!scope.ok) return Promise.resolve(scope);
  const suffix = scope.query;
  return directVoidOrAction(
    `/v1/tenants/me/mcp-servers/${encodeURIComponent(serverId)}${suffix}`,
    { method: "DELETE" },
    () => removeMcpServer(serverId, workspace),
  );
}
