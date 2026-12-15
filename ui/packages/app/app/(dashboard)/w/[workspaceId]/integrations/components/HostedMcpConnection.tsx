"use client";

import { ServiceMark, Button, Spinner } from "@agentsfleet/design-system";
import { useRouter } from "next/navigation";
import { useEffect, useState } from "react";
import type { ConnectorCatalogEntry } from "@/lib/api/connectors";

const PAGE_SHOW_EVENT = "pageshow";
const REDIRECTING_LABEL = "Redirecting…";

export function HostedMcpConnection({workspace, entry}: {workspace: string; entry: ConnectorCatalogEntry}) {
  const router = useRouter();
  const status = entry.connected ? "Connection settings unavailable" : entry.configured ? "Not connected" : "Requires platform setup";
  return <li id={`app-${entry.id}`} tabIndex={-1} aria-label={entry.display_name} className="target:ring-2 target:ring-pulse flex flex-wrap items-center gap-lg p-xl">
    <div className="flex min-w-0 grow basis-48 items-center gap-md">
      <ServiceMark service={entry.id} />
      <div className="min-w-0"><strong className="wrap-anywhere text-label">{entry.display_name}</strong>
        <p aria-live="polite" className="mt-xs text-label text-muted-foreground">{status}</p></div>
    </div>
    {entry.connected ? <Button variant="outline" onClick={() => router.refresh()}>Refresh settings</Button>
      : entry.configured && <HostedSignIn workspace={workspace} provider={entry.id} label={`Sign in to ${entry.display_name}`} />}
  </li>;
}

export function HostedSignIn({workspace, provider, label}: {workspace: string; provider: string; label: string}) {
  const [pending, setPending] = useState(false);
  useEffect(() => {
    const restore = (event: PageTransitionEvent) => {
      if (event.persisted) setPending(false);
    };
    const recoverFocus = () => setPending(false);
    window.addEventListener(PAGE_SHOW_EVENT, restore);
    window.addEventListener("focus", recoverFocus);
    return () => {
      window.removeEventListener(PAGE_SHOW_EVENT, restore);
      window.removeEventListener("focus", recoverFocus);
    };
  }, []);
  function connect() {
    setPending(true);
    window.location.assign(`/api/connectors/${encodeURIComponent(provider)}/start?workspace_id=${encodeURIComponent(workspace)}`);
  }
  return (
    <Button type="button" variant="outline" disabled={pending} aria-busy={pending || undefined} onClick={connect}>
      {pending ? <Spinner size="sm" aria-hidden="true" /> : null}
      {pending ? REDIRECTING_LABEL : label}
    </Button>
  );
}
