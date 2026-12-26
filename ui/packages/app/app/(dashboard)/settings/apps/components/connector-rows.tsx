"use client";

import { workspaceScope } from "@/lib/connectors/workspace";
import type { ActionResult } from "@/lib/actions/with-token";
import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import { useCallback, useEffect, useState, useTransition, type ReactNode } from "react";
import { useRouter } from "next/navigation";
import { Alert, Button, ServiceMark, ServiceStatus, Spinner } from "@agentsfleet/design-system";
import { disconnectConnectorAction } from "../connector-actions";
import { directVoidOrAction } from "@/lib/auth/browser-api";
import { presentErrorString, unexpectedErrorMessage } from "@/lib/errors";
import { CaretDownIcon } from "@phosphor-icons/react/ssr";
import { EVENTS } from "@/lib/analytics/events";
import { captureProductEvent } from "@/lib/analytics/posthog";

type ConnectorRowProps = {
  entry: ConnectorCatalogEntry;
  workspaceId?: string;
  onRequest: () => void;
  hidden: boolean;
};

const NOT_CONNECTED_LABEL = "Not connected";
const CONNECTING_LABEL = "Connecting…";
const DISCONNECTING_LABEL = "Disconnecting…";
const PAGE_SHOW_EVENT = "pageshow";
const CONNECT_LABEL = "Connect";
const DISCONNECT_LABEL = "Disconnect";
const ROW_ACTION = "col-start-2 row-start-3 justify-self-start max-summary:min-h-11 @sm:col-start-3 @sm:row-start-1 @sm:justify-self-end @lg:col-start-4";
const REQUEST_CONNECTOR_LABEL = "Request access";
const CONNECTION_HINTS: Record<string, string> = {
  github: "Two-way sync active: pull requests and comments wake subscribed fleets and receive replies automatically.",
  slack: "Two-way sync active: mention the app in public or private channels, or send it a direct message.",
  pushover: "To get alerts on your phone, install Pushover for iOS or Android and sign in with the same Pushover account.",
};
const ALWAYS_SHOWN_HINTS: ReadonlySet<string> = new Set(["pushover"]);

/** The line under every app's name: what a fleet can do with it. */
export function AppDescription({children}: {children: ReactNode}) {
  return <p className="text-label text-muted-foreground max-summary:text-eyebrow max-summary:leading-4">{children}</p>;
}

/** The sign-in callback can arrive before the catalogue row is mounted. */
export function useReturningAppFocus() {
  const router = useRouter();
  return useCallback((row: HTMLElement | null) => {
    if (!row || window.location.hash !== `#${row.id}`) return;
    row.focus();
    if (document.activeElement !== row) return;

    // Clear the router's URL too so a settings refresh cannot restore the hash.
    const {pathname, search} = window.location;
    router.replace(pathname + search, {scroll: false});
  }, [router]);
}

export function OAuthConnectorRow({entry, workspaceId, onRequest, hidden}: ConnectorRowProps) {
  const focusReturningApp = useReturningAppFocus();
  const [expanded, setExpanded] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const {connecting, connect} = useConnectorRedirect(entry.id, workspaceId);
  const {disconnecting, disconnect} = useDisconnect(entry, workspaceId, setError);
  const isConnected = entry.connected;
  const identity = entry.label === entry.display_name ? null : entry.label;
  const hint = (isConnected || ALWAYS_SHOWN_HINTS.has(entry.id)) && Object.hasOwn(CONNECTION_HINTS, entry.id) ? CONNECTION_HINTS[entry.id] : null;
  const pending = connecting || disconnecting;
  const actionLabel = pending
    ? disconnecting ? DISCONNECTING_LABEL : CONNECTING_LABEL
    : isConnected ? DISCONNECT_LABEL : CONNECT_LABEL;
  return <div ref={focusReturningApp} id={`app-${entry.id}`} hidden={hidden} tabIndex={-1} data-testid={`integration-${entry.id}`}
    className="scroll-mt-lg px-md py-[9px] hover:bg-card focus-within:bg-card @sm:px-xl">
    <div className="grid min-w-0 grid-cols-[auto_minmax(0,1fr)] items-center gap-x-md gap-y-xs wrap-anywhere @sm:grid-cols-[auto_minmax(0,1fr)_auto] @lg:grid-cols-[auto_minmax(8rem,1.2fr)_minmax(0,0.8fr)_9rem]">
      <span className="self-start @sm:self-center @max-sm:[&>[data-slot=provider-mark]]:size-8!"><ServiceMark service={entry.id} /></span>
      <div className="min-w-0">
        <h3 className="text-description font-bold">{hint ? <button type="button" className="relative flex items-center gap-sm text-left hover:underline focus-visible:ring-2 after:absolute after:inset-x-0 after:-inset-y-1.5 max-summary:after:-top-2 max-summary:after:-bottom-4"
            aria-expanded={expanded} aria-controls={`about-${entry.id}`} onClick={() => setExpanded(value => !value)}>
            {entry.display_name}<CaretDownIcon aria-hidden="true" size={14} className={expanded ? "shrink-0 rotate-180" : "shrink-0"} />
          </button> : entry.display_name}</h3>
        <AppDescription>{entry.description}</AppDescription>
      </div>
      <ServiceStatus tone={isConnected ? "success" : "neutral"} className="col-start-2 row-start-2 @sm:col-span-2 @sm:col-start-2 @lg:col-span-1 @lg:col-start-3 @lg:row-start-1" aria-live="polite">
            {isConnected ? `Connected${identity ? ` · ${identity}` : ""}` : entry.configured ? NOT_CONNECTED_LABEL : "Requires platform setup"}
      </ServiceStatus>
      {/* Disconnect keeps focus on this button while the catalog refreshes. */}
      {isConnected || entry.configured ? <Button
        variant={isConnected ? "ghost" : "outline"}
        disabled={connecting}
        aria-disabled={disconnecting || undefined}
        aria-busy={pending || undefined}
        aria-label={pending ? actionLabel : `${actionLabel} ${entry.display_name}`}
        className={`${ROW_ACTION} aria-disabled:cursor-wait aria-disabled:opacity-50`}
        onClick={disconnecting ? undefined : isConnected ? disconnect : () => {setError(null); connect();}}
      >
        {pending ? <Spinner size="sm" aria-hidden="true" /> : null}{actionLabel}
      </Button> : <Button variant="outline" className={ROW_ACTION} aria-label={`Request access to ${entry.display_name}`} onClick={() => {
        captureProductEvent(EVENTS.integration_requested, {integration_id: entry.id, integration_name: entry.display_name}); onRequest();
      }}>{REQUEST_CONNECTOR_LABEL}</Button>}
    </div>
    {hint && <p id={`about-${entry.id}`} hidden={!expanded} className="py-md text-label text-muted-foreground pl-11 @sm:pl-[52px]">{hint}</p>}
    {error ? <Alert className="mt-lg" variant="destructive">{error}</Alert> : null}
  </div>;
}

export function useConnectorRedirect(provider: string, workspaceId?: string) {
  const [connecting, setConnecting] = useState(false);
  useEffect(() => {
    if (!connecting) return;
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
  }, [connecting]);

  function connect() {
    setConnecting(true);
    const suffix = workspaceId === undefined ? "" : `?workspace_id=${encodeURIComponent(workspaceId)}`;
    window.location.assign(`/api/connectors/${encodeURIComponent(provider)}/start${suffix}`);
  }
  return {connecting, connect};
}

/** Drops one organization app's grant, native or hosted. */
export function disconnectApp(provider: string, workspaceId?: string): Promise<ActionResult<void>> {
  const scope = workspaceScope(workspaceId);
  if (!scope.ok) return Promise.resolve(scope);
  const suffix = scope.query;
  return directVoidOrAction(
    `/v1/tenants/me/connectors/${encodeURIComponent(provider)}${suffix}`,
    { method: "DELETE" },
    () => disconnectConnectorAction(provider, workspaceId),
  );
}

function useDisconnect(entry: ConnectorCatalogEntry, workspaceId: string | undefined, setError: (error: string | null) => void) {
  const router = useRouter();
  const [disconnecting, startDisconnect] = useTransition();

  function disconnect() {
    setError(null);
    startDisconnect(async () => {
      try {
        const result = await disconnectApp(entry.id, workspaceId);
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
