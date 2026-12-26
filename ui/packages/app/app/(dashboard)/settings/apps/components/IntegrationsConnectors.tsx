"use client";

import { Button, DashboardPanel, Input, Section } from "@agentsfleet/design-system";
import { createContext, useContext, useRef, useState, useTransition, type ReactNode } from "react";
import { useRouter } from "next/navigation";
import { useWorkspaceNotice, WorkspaceNotice } from "@/components/layout/WorkspaceNotice";
import { type ConnectorCatalogEntry } from "@/lib/api/connectors";
import { OAuthConnectorRow } from "./connector-rows";

/** Drawn by the layout on the server, so their artwork stays out of the browser bundle. */
type Icons = Record<"search" | "jump" | "add" | "edit" | "remove", ReactNode>;
const Directory = createContext<{query: string; clear: () => void; icons: Partial<Icons>}>({query: "", clear: () => {}, icons: {}});

/** What the app and MCP lists share: one search and one set of icons. */
export function useDirectory() {
  const {query, clear, icons} = useContext(Directory);
  // An app is found by its name, id, account, description or keywords, and a server by its own names too.
  const matches = (app: ConnectorCatalogEntry | undefined, ...names: string[]) =>
    [...names, app?.display_name, app?.id, app?.label, app?.description, ...(app?.keywords ?? [])]
      .some(text => text?.toLowerCase().includes(query));
  return {matches, clear, icons};
}

export function ConnectionDirectory({icons, children}: {icons: Icons; children: ReactNode}) {
  const [search, setSearch] = useState("");
  const searchInput = useRef<HTMLInputElement>(null);
  const label = "Search apps and MCP servers";
  const clear = () => setSearch("");
  return <Directory value={{query: search.trim().toLowerCase(), clear, icons}}>
    <div className="flex flex-wrap items-center justify-between gap-sm">
      <div className="relative min-w-0 grow basis-72 sm:max-w-search">
        {icons.search}
        <Input ref={searchInput} type="search" aria-label={label} placeholder="Search apps & tools" value={search} className="min-h-11 w-full pl-9"
          onChange={event => setSearch(event.target.value)} />
      </div>
      {search ? <Button variant="ghost" onClick={() => {clear(); searchInput.current?.focus();}}>Clear search</Button> :
        <Button variant="ghost" onClick={() => {
          const section = document.getElementById("mcp-servers");
          section?.focus({preventScroll: true});
          section?.scrollIntoView({block: "start"});
        }}>MCP servers {icons.jump}</Button>}
    </div>
    {children}
  </Directory>;
}

const CONNECTOR_REQUESTED_MESSAGE = "Requested";

export function RetryConnectors() {
  const [refreshing, startRefresh] = useTransition();
  const router = useRouter();
  return <Button variant="secondary" disabled={refreshing} onClick={() => startRefresh(() => router.refresh())}>{refreshing ? "Retrying…" : "Retry"}</Button>;
}

export default function IntegrationsConnectors({
  workspaceId,
  organization,
  catalog,
  unavailable,
}: {
  workspaceId?: string;
  organization?: string;
  catalog: readonly ConnectorCatalogEntry[];
  /** Shown in place of the list when it could not be read. */
  unavailable?: ReactNode;
}) {
  const { notice, showNotice } = useWorkspaceNotice();
  const {matches} = useDirectory();
  const visible = new Set(catalog.filter(entry => matches(entry)));
  const connected = catalog.filter(entry => visible.has(entry) && entry.connected).length;

  return (
    <Section aria-label="App connections" data-testid="integrations-connectors">
      <div className="flex flex-wrap items-center justify-between gap-sm">
        <div className="min-w-0">
          <h2 className="text-body font-semibold">App connections</h2>
          {organization && <p className="mt-xs wrap-anywhere text-label text-muted-foreground">Disconnecting an app affects every workspace in {organization}’s organization.</p>}
        </div>
        {!!catalog.length && <output className="text-label text-muted-foreground">{connected} of {visible.size} connected</output>}
      </div>
      {unavailable ?? <>
        {!visible.size && <p className="text-label text-muted-foreground">{catalog.length ? "No matching apps" : "No apps yet"}</p>}
        <DashboardPanel padding="none" className="@container overflow-clip rounded-lg border-horizon divide-y divide-horizon bg-transparent" hidden={!visible.size}>
          {catalog.map(entry => <OAuthConnectorRow key={entry.id} entry={entry} hidden={!visible.has(entry)} workspaceId={workspaceId}
            onRequest={() => showNotice("success", CONNECTOR_REQUESTED_MESSAGE)} />)}
        </DashboardPanel>
      </>}
      <WorkspaceNotice notice={notice} />
    </Section>
  );
}
