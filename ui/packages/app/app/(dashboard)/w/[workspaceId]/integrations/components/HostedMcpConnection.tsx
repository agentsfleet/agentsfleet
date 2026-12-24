"use client";

import { ServiceMark, ServiceStatus, Button, Spinner, cn } from "@agentsfleet/design-system";
import { useRouter } from "next/navigation";
import { useConnectorRedirect } from "./connector-rows";
import type { ConnectorCatalogEntry } from "@/lib/api/connectors";

const REDIRECTING_LABEL = "Redirecting…";

export function HostedMcpConnection({workspace, entry, hidden, onToken, tokenId}: {onToken?: () => void; tokenId?: string; hidden?: boolean; workspace: string; entry: ConnectorCatalogEntry}) {
  const router = useRouter();
  const status = entry.connected ? "Connection settings unavailable" : entry.configured ? "Not connected" : "Requires platform setup";
  return <li hidden={hidden} id={`app-${entry.id}`} tabIndex={-1} aria-label={entry.display_name}
    className={cn("ring-inset target:ring-2 target:ring-pulse grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-md px-xl py-md hover:bg-muted focus-within:bg-muted max-summary:gap-md max-summary:px-md max-summary:[&>[data-slot=provider-mark]]:size-8!", hidden && "hidden")}>
    <ServiceMark service={entry.id} state={entry.configured && !entry.connected ? "sign-in" : undefined} />
    <div className="min-w-0 wrap-anywhere">
      <strong className="block text-description font-bold max-summary:text-label">{entry.display_name}</strong>
      {entry.mcp && <p className="text-label text-muted-foreground max-summary:text-eyebrow max-summary:leading-4">
        {entry.mcp.description}<span aria-hidden="true" className="max-summary:hidden"> · </span>
        <span className="max-summary:block max-summary:text-text-dim">{new URL(entry.mcp.resource).hostname}</span>
      </p>}
      {(!entry.configured || entry.connected || !entry.mcp) && <ServiceStatus>{status}</ServiceStatus>}
    </div>
    <div className="flex flex-row-reverse items-center gap-xs max-summary:flex-col max-summary:items-end max-summary:gap-0 max-summary:[&>button]:px-sm max-summary:[&>button]:min-w-15">
    {entry.connected ? <Button variant="outline" onClick={() => router.refresh()}>Refresh settings</Button>
      : entry.configured && <HostedSignIn workspace={workspace} provider={entry.id} label={`Sign in to ${entry.display_name}`} />}
    {onToken && <Button variant="ghost" id={tokenId} aria-label={`Use ${entry.display_name} API key`} onClick={onToken}><span><span className="max-summary:hidden">Use </span>API key</span></Button>}
    </div>
  </li>;
}

export function HostedSignIn({workspace, provider, label}: {workspace: string; provider: string; label: string}) {
  const {connecting: pending, connect} = useConnectorRedirect(provider, workspace);
  return (
    <Button type="button" variant="outline" disabled={pending} aria-label={pending ? REDIRECTING_LABEL : label} aria-busy={pending || undefined} onClick={connect}>
      {pending ? <Spinner size="sm" aria-hidden="true" /> : null}
      {pending ? REDIRECTING_LABEL : label.startsWith("Sign in to ") ? "Sign in" : label}
    </Button>
  );
}
