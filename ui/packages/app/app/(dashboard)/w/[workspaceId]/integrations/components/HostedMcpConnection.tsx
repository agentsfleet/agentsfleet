"use client";

import { Button } from "@agentsfleet/design-system";
import { PlugsConnectedIcon } from "@phosphor-icons/react/ssr";
import { useRouter } from "next/navigation";
import { useState, useTransition } from "react";
import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import { startConnectAction } from "../connector-actions";

export function HostedMcpConnection({workspace, entry}: {workspace: string; entry: ConnectorCatalogEntry}) {
  const router = useRouter();
  const status = entry.connected ? "Connection settings unavailable" : entry.configured ? "Not connected" : "Requires platform setup";
  return <li id={`app-${entry.id}`} tabIndex={-1} aria-label={entry.display_name} className="target:ring-2 target:ring-pulse flex flex-wrap items-center gap-lg p-xl">
    <div className="flex min-w-0 grow basis-48 items-center gap-md">
      <PlugsConnectedIcon size={20} className="shrink-0 text-muted-foreground" aria-hidden="true" />
      <div className="min-w-0"><strong className="wrap-anywhere text-label">{entry.display_name}</strong>
        <p aria-live="polite" className="mt-xs text-label text-muted-foreground">{status}</p></div>
    </div>
    {entry.connected ? <Button variant="outline" onClick={() => router.refresh()}>Refresh settings</Button>
      : entry.configured && <HostedSignIn workspace={workspace} provider={entry.id} label={`Sign in to ${entry.display_name}`} />}
  </li>;
}

export function HostedSignIn({workspace, provider, label}: {workspace: string; provider: string; label: string}) {
  const [error, setError] = useState("");
  const [pending, start] = useTransition();
  function connect() {
    setError("");
    start(async () => {
      try {
        const result = await startConnectAction(provider, workspace);
        if (result.ok) window.location.assign(result.data.install_url);
        else setError("Sign-in could not start. Try again.");
      } catch {setError("Connection request interrupted. Try again.");}
    });
  }
  return <>
    <Button type="button" variant="outline" disabled={pending} onClick={connect}>{label}</Button>
    {error && <p role="alert" className="basis-full text-label text-destructive">{error}</p>}
  </>;
}
