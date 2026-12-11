"use client";

import { Button } from "@agentsfleet/design-system";
import { PlugsConnectedIcon } from "@phosphor-icons/react/ssr";
import { useRouter } from "next/navigation";
import { useState, useTransition } from "react";
import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import { startConnectAction } from "../connector-actions";

export function HostedMcpConnection({workspace, entry}: {workspace: string; entry: ConnectorCatalogEntry}) {
  const [error, setError] = useState("");
  const [pending, start] = useTransition();
  const router = useRouter();
  const status = entry.connected ? "Connection settings unavailable" : entry.configured ? "Not connected" : "Requires platform setup";

  function connect() {
    setError("");
    start(async () => {
      try {
        const result = await startConnectAction(entry.id, workspace);
        if (result.ok) window.location.assign(result.data.install_url);
        else setError("Sign-in could not start. Try again.");
      } catch {setError("Connection request interrupted. Try again.");}
    });
  }
  return <li aria-label={entry.display_name} className="flex flex-wrap items-center gap-lg p-xl">
    <div className="flex min-w-0 grow basis-48 items-center gap-md">
      <PlugsConnectedIcon size={20} className="shrink-0 text-muted-foreground" aria-hidden="true" />
      <div className="min-w-0"><strong className="wrap-anywhere text-label">{entry.display_name}</strong>
        <p aria-live="polite" className="mt-xs text-label text-muted-foreground">{status}</p></div>
    </div>
    {entry.connected ? <Button variant="outline" onClick={() => router.refresh()}>Refresh settings</Button>
      : entry.configured && <Button variant="outline" disabled={pending} onClick={connect}>Sign in to {entry.display_name}</Button>}
    {error && <p role="alert" className="basis-full text-label text-destructive">{error}</p>}
  </li>;
}
