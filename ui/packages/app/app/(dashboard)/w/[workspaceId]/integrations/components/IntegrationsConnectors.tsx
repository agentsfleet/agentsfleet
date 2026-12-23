"use client";

import { Button, EmptyState, Section } from "@agentsfleet/design-system";
import { useMemo, useTransition } from "react";
import { useRouter } from "next/navigation";
import { useWorkspaceNotice, WorkspaceNotice } from "@/components/layout/WorkspaceNotice";
import { PlugsConnectedIcon } from "@phosphor-icons/react/ssr";
import { type ConnectorCatalogEntry } from "@/lib/api/connectors";
import { OAuthConnectorRow } from "./connector-rows";

const CONNECTOR_REQUESTED_MESSAGE = "Requested";

// The diagnosable shape of a failed catalog fetch, captured server-side in
// page.tsx (console logging is lint-banned in app source, so the code/status is
// surfaced here instead — the RFC 7807 error_code is the public, documented id).
// `status` is null when the failure wasn't an ApiError (no HTTP status to show).
export type ConnectorFetchError = { code: string; status: number | null };

// Empty catalog always means the fetch failed (the list is registry-driven and
// never legitimately empty), so name the cause when we have it. A null status
// renders as the code alone — never a fabricated "· 0".
function connectorsLoadFailedDescription(err: ConnectorFetchError | null | undefined): string {
  const detail = err ? ` (${err.code}${err.status === null ? "" : ` · ${err.status}`})` : "";
  return `Something went wrong fetching the connector list${detail} — refresh to try again.`;
}

export default function IntegrationsConnectors({
  workspaceId,
  catalog,
  catalogError = null,
}: {
  workspaceId: string;
  catalog: readonly ConnectorCatalogEntry[];
  catalogError?: ConnectorFetchError | null;
}) {
  const { notice, showNotice } = useWorkspaceNotice();
  const [refreshing, startRefresh] = useTransition();
  const router = useRouter();
  const cards = useMemo(() => catalog.map(entry => (
    <OAuthConnectorRow key={entry.id} entry={entry} workspaceId={workspaceId}
      onRequest={() => showNotice("success", CONNECTOR_REQUESTED_MESSAGE)} />
  )), [catalog, workspaceId, showNotice]);

  return (
    <Section aria-label="App connections" data-testid="integrations-connectors">
      <h2 className="text-body font-semibold">App connections</h2>
      {catalog.length === 0 ? (
        // The catalog is registry-driven (Slack/GitHub/Zoho/Jira/Linear/…),
        // never legitimately empty — an empty list here always means the
        // fetch failed and degraded via the page's catch-all. Say so
        // plainly instead of the ambiguous "no connectors" framing.
        <EmptyState
          data-testid="connectors-empty"
          icon={<PlugsConnectedIcon size={32} />}
          title="Couldn't load connectors"
          description={connectorsLoadFailedDescription(catalogError)}
          action={<Button variant="secondary" disabled={refreshing} onClick={() => startRefresh(() => router.refresh())}>{refreshing ? "Retrying…" : "Retry"}</Button>}
        />
      ) : (
        <div className="grid grid-cols-[repeat(auto-fit,minmax(min(100%,17rem),1fr))] gap-lg">
          {cards}
        </div>
      )}
      <WorkspaceNotice notice={notice} />
    </Section>
  );
}
