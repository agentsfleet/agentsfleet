"use client";

import { Button, DashboardPanel, EmptyState, Input, Section } from "@agentsfleet/design-system";
import { createContext, useContext, useState, useTransition, type ReactNode } from "react";
import { ArrowDownIcon, MagnifyingGlassIcon, PlugsConnectedIcon } from "@phosphor-icons/react/ssr";
import { useRouter } from "next/navigation";
import { useWorkspaceNotice, WorkspaceNotice } from "@/components/layout/WorkspaceNotice";
import { type ConnectorCatalogEntry } from "@/lib/api/connectors";
import { OAuthConnectorRow } from "./connector-rows";

const Filter = createContext({query: "", clear: () => {}});
export const useConnectionFilter = () => useContext(Filter);

export function ConnectionDirectory({children}: {children: ReactNode}) {
  const [search, setSearch] = useState("");
  const label = "Search apps and MCP servers";
  const clear = () => setSearch("");
  return <Filter value={{query: search.trim().toLowerCase(), clear}}>
    <div className="flex flex-wrap items-center justify-between gap-sm">
      <div className="relative min-w-0 grow basis-72 sm:max-w-search">
        <MagnifyingGlassIcon size={16} className="pointer-events-none absolute left-lg top-1/2 -translate-y-1/2 text-text-dim" aria-hidden="true" />
        <Input type="search" aria-label={label} placeholder="Search apps & tools" value={search} className="min-h-11 w-full pl-9"
          onChange={event => setSearch(event.target.value)} />
      </div>
      {search ? <Button variant="ghost" onClick={clear}>Clear search</Button> :
        <Button variant="ghost" onClick={() => {
          const section = document.getElementById("mcp-servers");
          section?.focus({preventScroll: true});
          section?.scrollIntoView({block: "start"});
        }}>MCP servers <ArrowDownIcon aria-hidden="true" /></Button>}
    </div>
    {children}
  </Filter>;
}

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
  const {query} = useConnectionFilter();
  const visible = new Set(catalog.filter(entry => [entry.display_name, entry.id, entry.label].some(text => text?.toLowerCase().includes(query))));
  const connected = catalog.filter(entry => visible.has(entry) && entry.connected).length;

  return (
    <Section aria-label="App connections" data-testid="integrations-connectors">
      <div className="flex flex-wrap items-center justify-between gap-sm">
        <h2 className="text-body font-semibold">App connections</h2>
        {!!catalog.length && <output className="text-label text-muted-foreground">{connected} of {visible.size} connected</output>}
      </div>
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
      ) : <>
        {!visible.size && <p className="text-label text-muted-foreground">No matching apps</p>}
        <DashboardPanel padding="none" className="@container overflow-clip rounded-lg border-horizon divide-y divide-horizon bg-transparent" hidden={!visible.size}>
          {catalog.map(entry => <OAuthConnectorRow key={entry.id} entry={entry} hidden={!visible.has(entry)} workspaceId={workspaceId}
            onRequest={() => showNotice("success", CONNECTOR_REQUESTED_MESSAGE)} />)}
        </DashboardPanel>
      </>}
      <WorkspaceNotice notice={notice} />
    </Section>
  );
}
