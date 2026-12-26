"use client";

import { Button, DashboardPanel, Section } from "@agentsfleet/design-system";
import { lazy, Suspense, useId, useMemo, useRef, useState } from "react";
import { useRouter } from "next/navigation";
import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import { useDirectory } from "./IntegrationsConnectors";
import { serverRows } from "../server-rows";
import { tokenPresets, type Preset } from "../mcp-presets";
import { HostedMcpConnection } from "./HostedMcpConnection";
import { McpServerRow } from "./McpServerRow";
import type { McpServer } from "@/lib/api/mcp-servers";

type Props = {organization?: string; hosted?: ConnectorCatalogEntry[]; workspace?: string; servers: McpServer[] | null};
const NO_HOSTED: ConnectorCatalogEntry[] = [];
const ServerEditor = lazy(() => import("./McpServerEditor").then(module => ({default: module.McpServerEditor})));

/** The servers as last read, with an edit shown before the page reads them again. */
function useServers(servers: McpServer[] | null) {
  const [rows, setRows] = useState(servers);
  const [snapshot, setSnapshot] = useState(servers);
  if (servers !== snapshot) { setSnapshot(servers); setRows(servers); }
  const update = (server: McpServer) => setRows(current => current && (
    current.some(row => row.id === server.id) ? current.map(row => row.id === server.id ? server : row) : [...current, server]));
  const remove = (id: string) => setRows(current => current && current.filter(row => row.id !== id));
  return {rows, update, remove};
}

/** Sends focus back to the control a dialog was opened from, by its id. */
function useReturnFocus() {
  const target = useRef<string | null>(null);
  const restore = (event: Event) => {
    const control = target.current && document.getElementById(target.current);
    if (control) {
      event.preventDefault();
      control.focus();
      target.current = null;
    }
  };
  return {returnTo: (id: string) => {target.current = id;}, restore};
}

export function McpServersSection({workspace, organization, servers, hosted = NO_HOSTED}: Props) {
  const router = useRouter();
  const {rows, update, remove} = useServers(servers);
  const items = useMemo(() => serverRows(hosted, rows ?? []), [hosted, rows]);
  const {matches, clear, icons} = useDirectory();
  const presets = useMemo(() => tokenPresets(hosted), [hosted]);
  const visible = new Set(items.filter(({app, server}) => server
    ? matches(app ?? hosted.find(entry => entry.mcp?.resource === server.endpoint_url), server.display_name, server.slug) : matches(app)));
  const prefix = useId();
  const add = useRef<HTMLButtonElement>(null);
  const {returnTo, restore} = useReturnFocus();
  const [editor, setEditor] = useState<McpServer | "new" | null>(null);
  const [initialPreset, setInitialPreset] = useState<Preset>();
  function create(preset?: Preset) {
    returnTo(prefix + (preset ? "-" + preset.name : "-add"));
    setInitialPreset(preset);
    setEditor("new");
  }
  function row(server: McpServer, hidden: boolean, app?: ConnectorCatalogEntry) {
    const actionId = prefix + server.id;
    return <McpServerRow key={server.id} hidden={hidden} actionId={actionId} server={server} app={app} workspace={workspace} organization={organization}
      edit={() => {returnTo(actionId + "-edit"); setEditor(server);}}
      remove={() => {remove(server.id); requestAnimationFrame(() => add.current?.focus());}} />;
  }
  const managedEditor = editor !== null && editor !== "new" && hosted.some(entry => entry.id === editor.slug);
  return <Section aria-label="MCP servers" id="mcp-servers" tabIndex={-1} className="scroll-mt-lg">
    <div className="flex items-center justify-between gap-md">
      <div className="min-w-0 grow">
        <h2 className="text-body font-semibold max-summary:text-label">MCP servers</h2>
        <p className="mt-xs text-label text-muted-foreground max-summary:text-eyebrow">Shared across your organization. Set access per fleet in Summary.</p>
      </div>
      {rows && <Button aria-label="Add MCP server" ref={add} id={prefix + "-add"} onClick={() => create()}>{icons.add}<span>Add<span className="max-summary:hidden"> MCP server</span></span></Button>}
    </div>
    {rows === null ? <div role="alert">MCP servers unavailable. <Button variant="ghost" onClick={() => router.refresh()}>Retry</Button></div>
      : <DashboardPanel padding="none" className="overflow-clip border-border-subtle">
        {items.length === 0 ? <div className="p-xl"><strong className="text-label">No MCP servers yet.</strong>
          <p className="mt-xs text-label text-muted-foreground">Add a remote HTTPS server to make its tools available to your fleets.</p></div>
          : <>
            {!visible.size && <p className="p-xl text-label text-muted-foreground">No matching MCP servers</p>}
            <ul className="divide-y divide-border-subtle">{items.map(item =>
              item.server ? row(item.server, !visible.has(item), item.app) :
                <HostedMcpConnection onToken={item.app.mcp?.token && !item.app.connected ? () => create(presets.find(p => p.id === item.app.id)) : undefined}
                  tokenId={prefix + "-" + item.app.display_name} key={item.app.id} hidden={!visible.has(item)} workspace={workspace} entry={item.app} />)}</ul>
          </>}
      </DashboardPanel>}
    {editor && <Suspense fallback={<output>Opening server settings…</output>}>
      <ServerEditor
        presets={presets}
        canReconnect={editor !== "new" && hosted.some(entry => entry.id === editor.slug && entry.configured)}
        initialPreset={editor === "new" ? initialPreset : undefined}
        managed={managedEditor}
        server={editor === "new" ? null : editor}
        servers={rows ?? []}
        workspace={workspace}
        close={() => setEditor(null)}
        restoreFocus={restore}
        saved={server => {clear(); returnTo(prefix + server.id); update(server); setEditor(null); router.refresh();}}
      />
    </Suspense>}
  </Section>;
}
