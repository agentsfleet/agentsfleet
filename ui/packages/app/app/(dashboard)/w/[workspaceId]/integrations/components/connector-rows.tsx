"use client";

import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import { useEffect, useState, useTransition } from "react";
import { useRouter } from "next/navigation";
import { Alert, Button, ServiceMark, Spinner } from "@agentsfleet/design-system";
import { disconnectConnectorAction } from "../connector-actions";
import { directVoidOrAction } from "@/lib/auth/browser-api";
import { presentErrorString, unexpectedErrorMessage } from "@/lib/errors";
import { EVENTS } from "@/lib/analytics/events";
import { captureProductEvent } from "@/lib/analytics/posthog";

type ConnectorRowProps = {
  entry: ConnectorCatalogEntry;
  workspaceId: string;
  onRequest: () => void;
};

const NOT_CONNECTED_LABEL = "Not connected";
const CONNECTED_LABEL = "Connected";
const CONNECTING_LABEL = "Connecting…";
const DISCONNECTING_LABEL = "Disconnecting…";
const PAGE_SHOW_EVENT = "pageshow";
const CONNECT_LABEL = "Connect";
const DISCONNECT_LABEL = "Disconnect";
const REQUEST_CONNECTOR_LABEL = "Request access";
const CONNECTION_HINTS: Record<string, string> = {
  github: "Two-way sync active: pull requests and comments wake subscribed fleets and receive replies automatically.",
  slack: "Two-way sync active: mention the app in public or private channels, or send it a direct message.",
  jira: "Two-way sync active: Jira issues and comments wake subscribed fleets and post replies back to the issue.",
  linear: "Two-way sync active: Linear issues and comments wake subscribed fleets and post replies back to the issue.",
  zoho: "Two-way sync active: Zoho Desk tickets wake subscribed fleets and post replies back to the ticket.",
  pushover: "To get alerts on your phone, install Pushover for iOS or Android and sign in with the same Pushover account.",
};
const ALWAYS_SHOWN_HINTS: ReadonlySet<string> = new Set(["pushover"]);

export function OAuthConnectorRow({entry, workspaceId, onRequest}: ConnectorRowProps) {
  const [error, setError] = useState<string | null>(null);
  const {connecting, connect} = useConnect(entry, workspaceId, setError);
  const {disconnecting, disconnect} = useDisconnect(entry, workspaceId, setError);
  const isConnected = entry.connected;
  const identity = entry.label;
  const pending = connecting || disconnecting;
  const actionLabel = pending
    ? disconnecting ? DISCONNECTING_LABEL : CONNECTING_LABEL
    : isConnected ? DISCONNECT_LABEL : CONNECT_LABEL;
  return <div id={`app-${entry.id}`} tabIndex={-1} data-testid={`integration-${entry.id}`} className="target:ring-2 target:ring-pulse flex min-w-0 flex-col rounded-md border border-border-subtle bg-card p-xl">
    <div className="grid min-w-0 flex-1 grid-cols-[auto_minmax(0,1fr)] items-start gap-lg">
      <ServiceMark service={entry.id} />
      <div className="min-w-0 wrap-anywhere">
        <h3 className="text-label font-medium">{entry.display_name}</h3>
        <p className="mt-xs text-label text-muted-foreground" aria-live="polite">{isConnected ? `${CONNECTED_LABEL}${identity ? ` · ${identity}` : ""}` : entry.configured ? NOT_CONNECTED_LABEL : "Requires platform setup"}</p>
      </div>
      <div className="col-span-full">
        {(isConnected || ALWAYS_SHOWN_HINTS.has(entry.id)) && Object.hasOwn(CONNECTION_HINTS, entry.id) ? (
          <p className="text-label text-muted-foreground">{CONNECTION_HINTS[entry.id]}</p>
        ) : null}
      </div>
      {/* Disconnect keeps focus on this button while the catalog refreshes. */}
      {isConnected || entry.configured ? <Button
        variant="outline"
        disabled={connecting}
        aria-disabled={disconnecting || undefined}
        aria-busy={pending || undefined}
        aria-label={pending ? actionLabel : `${actionLabel} ${entry.display_name}`}
        className="col-span-full self-end aria-disabled:cursor-wait aria-disabled:opacity-50"
        onClick={disconnecting ? undefined : isConnected ? disconnect : connect}
      >
        {pending ? <Spinner size="sm" aria-hidden="true" /> : null}{actionLabel}
      </Button> : <Button variant="outline" className="col-span-full self-end" aria-label={`Request access to ${entry.display_name}`} onClick={() => {
        captureProductEvent(EVENTS.integration_requested, {integration_id: entry.id, integration_name: entry.display_name}); onRequest();
      }}>{REQUEST_CONNECTOR_LABEL}</Button>}
    </div>
    {error ? <Alert className="mt-lg" variant="destructive">{error}</Alert> : null}
  </div>;
}

function useConnect(entry: ConnectorCatalogEntry, workspaceId: string, setError: (error: string | null) => void) {
  const [connecting, setConnecting] = useState(false);
  useEffect(() => {
    const restore = (event: PageTransitionEvent) => {
      if (event.persisted) setConnecting(false);
    };
    const recoverFocus = () => setConnecting(false);
    window.addEventListener(PAGE_SHOW_EVENT, restore);
    window.addEventListener("focus", recoverFocus);
    return () => {
      window.removeEventListener(PAGE_SHOW_EVENT, restore);
      window.removeEventListener("focus", recoverFocus);
    };
  }, []);

  function connect() {
    setError(null);
    setConnecting(true);
    // Direct HTTP 302 start route avoids a Server Action POST round-trip.
    window.location.href = `/api/connectors/${encodeURIComponent(entry.id)}/start?workspace_id=${encodeURIComponent(workspaceId)}`;
  }
  return {connecting, connect};
}

function useDisconnect(entry: ConnectorCatalogEntry, workspaceId: string, setError: (error: string | null) => void) {
  const router = useRouter();
  const [disconnecting, startDisconnect] = useTransition();

  function disconnect() {
    setError(null);
    startDisconnect(async () => {
      try {
        const result = await directVoidOrAction(
          `/v1/workspaces/${encodeURIComponent(workspaceId)}/connectors/${encodeURIComponent(entry.id)}`,
          { method: "DELETE" },
          () => disconnectConnectorAction(entry.id, workspaceId),
        );
        if (!result.ok) {
          setError(presentErrorString({
            errorCode: result.errorCode,
            message: result.error,
            action: `disconnect ${entry.display_name}`,
          }));
          return;
        }
        startDisconnect(() => router.refresh());
      } catch (cause) {
        setError(unexpectedErrorMessage(cause, `disconnect ${entry.display_name}`));
      }
    });
  }
  return {disconnecting, disconnect};
}
