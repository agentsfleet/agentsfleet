"use client";

import { Button, SwitchIndicator } from "@agentsfleet/design-system";
import { PlugsConnectedIcon } from "@phosphor-icons/react/ssr";
import { useRouter } from "next/navigation";
import { useOptimistic, useState, useTransition } from "react";
import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import type { McpServer } from "@/lib/api/mcp-servers";
import { disconnectConnectorAction, startConnectAction } from "../connector-actions";
import { editMcpServer, testMcpServer } from "../mcp-actions";
import { failure } from "./mcp-errors";

type Action = {kind: "connect"} | {kind: "disconnect"} | {kind: "toggle" | "probe"; server: McpServer};

export function HostedMcpConnection({workspace, entry, server}: {workspace: string; entry: ConnectorCatalogEntry; server?: McpServer}) {
  const [error, setError] = useState("");
  const [probeFailed, setProbeFailed] = useState(false);
  const [operation, setOperation] = useState<Action["kind"] | null>(null);
  const [pending, start] = useTransition();
  const [enabled, toggle] = useOptimistic(server?.enabled ?? false);
  const router = useRouter();
  const failed = entry.connected && (probeFailed || !!server?.last_probe_error);
  const status = entry.connected ? failed ? "Connection failed" : "Connected" : entry.configured ? "Not connected" : "Requires platform setup";

  function act(action: Action) {
    if (pending) return;
    setOperation(action.kind);
    start(async () => {
      setError("");
      try {
        if (action.kind === "connect") {
          const result = await startConnectAction(entry.id, workspace);
          if (result.ok) window.location.assign(result.data.install_url);
          else setError("Sign-in could not start. Try again.");
          return;
        }
        if (action.kind === "disconnect") {
          const result = await disconnectConnectorAction(entry.id, workspace);
          if (!result.ok) setError(failure(result));
        } else if (action.kind === "probe") {
          const result = await testMcpServer(workspace, action.server.id);
          setProbeFailed(!result.ok || !result.data.connected);
          if (!result.ok) setError(failure(result));
        } else {
          const server = action.server;
          toggle(!server.enabled);
          const result = await editMcpServer(workspace, server.id, server.etag, {enabled: !server.enabled});
          if (!result.ok) setError(failure(result));
        }
        router.refresh();
      } catch {
        if (action.kind === "probe") setProbeFailed(true);
        setError("Connection request interrupted. Try again.");
      }
    });
  }

  return <li aria-label={entry.display_name} className="flex flex-wrap items-center gap-lg p-xl">
    <div className="flex min-w-0 grow basis-48 items-center gap-md">
      <PlugsConnectedIcon size={20} className="shrink-0 text-muted-foreground" aria-hidden="true" />
      <div className="min-w-0"><strong className="wrap-anywhere text-label">{entry.display_name}</strong>
        <p aria-live="polite" className="mt-xs text-label text-muted-foreground">{status}</p></div>
    </div>
    <div className="flex flex-wrap items-center gap-sm">
      {entry.connected && server && <>
        <Button variant="ghost" role="switch" aria-label={`Enable ${entry.display_name}`} aria-checked={enabled} aria-disabled={pending}
          className="gap-sm px-sm" onClick={() => act({kind: "toggle", server})}><SwitchIndicator checked={enabled} />{enabled ? "Enabled" : "Disabled"}</Button>
        <Button variant="outline" aria-disabled={pending} onClick={() => act({kind: "probe", server})}>
          {pending && operation === "probe" ? "Testing…" : failed ? "Retry" : "Test connection"}</Button>
      </>}
      {entry.configured && (!entry.connected || failed) && <Button variant="outline" aria-disabled={pending} onClick={() => act({kind: "connect"})}>
        {entry.connected ? "Sign in again" : `Sign in to ${entry.display_name}`}</Button>}
      {entry.connected && <Button variant="ghost" aria-disabled={pending} onClick={() => act({kind: "disconnect"})}>Disconnect</Button>}
    </div>
    {error && <p role="alert" className="basis-full text-label text-destructive">{error}</p>}
  </li>;
}
