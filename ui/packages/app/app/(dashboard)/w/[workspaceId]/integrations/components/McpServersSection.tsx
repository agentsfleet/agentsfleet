"use client";

import { Button, DashboardPanel, Section } from "@agentsfleet/design-system";
import { lazy, Suspense, useId, useMemo, useRef, useState } from "react";
import { useRouter } from "next/navigation";
import { PlusIcon } from "@phosphor-icons/react/ssr";
import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import { useConnectionFilter } from "./IntegrationsConnectors";
import { serverRows } from "../server-rows";
import { tokenPresets, type Preset } from "../mcp-presets";
import { HostedMcpConnection } from "./HostedMcpConnection";
import { McpServerRow } from "./McpServerRow";
import type { McpServer } from "@/lib/api/mcp-servers";

type Props = {hosted?: ConnectorCatalogEntry[]; workspace: string; servers: McpServer[] | null};
const NO_HOSTED: ConnectorCatalogEntry[] = [];
const ServerEditor = lazy(() => import("./McpServerEditor").then(module => ({default: module.McpServerEditor})));

export function McpServersSection({workspace, servers, hosted = NO_HOSTED}: Props) {
  const router = useRouter();
  const [rows, setRows] = useState(servers);
  const [snapshot, setSnapshot] = useState(servers);
  if (servers !== snapshot) { setSnapshot(servers); setRows(servers); }
  const items = useMemo(() => serverRows(hosted, rows ?? []), [hosted, rows]);
  const {query, clear} = useConnectionFilter();
  const presets = useMemo(() => tokenPresets(hosted), [hosted]);
  const matches = new Set(items.filter(item => {
    const server = "server" in item ? item.server : null;
    const entry = "entry" in item ? item.entry : item.signIn ?? hosted.find(row =>
      row.id === item.provider || row.mcp?.resource === server?.endpoint_url);
    return [server?.display_name, server?.slug, entry?.id, entry?.display_name,
      entry?.mcp?.description, ...(entry?.mcp?.keywords ?? [])].some(term => term?.toLowerCase().includes(query));
  }));
  const prefix = useId();
  const add = useRef<HTMLButtonElement>(null);
  const editorReturnFocus = useRef<string | null>(null);
  const [editor, setEditor] = useState<McpServer | "new" | null>(null);
  const [initialPreset, setInitialPreset] = useState<Preset>();
  function create(preset?: Preset) {
    editorReturnFocus.current = prefix + (preset ? "-" + preset.name : "-add");
    setInitialPreset(preset);
    setEditor("new");
  }
  const update = (server: McpServer) => setRows(current => current && (
    current.some(row => row.id === server.id) ? current.map(row => row.id === server.id ? server : row) : [...current, server]));
  function row(server: McpServer, hidden: boolean, provider?: string, signIn?: ConnectorCatalogEntry) {
    const actionId = prefix + server.id;
    return <McpServerRow key={server.id} hidden={hidden} actionId={actionId} server={server} workspace={workspace} provider={provider} signIn={signIn}
      edit={() => {editorReturnFocus.current = actionId + "-edit"; setEditor(server);}}
      remove={() => {
        setRows(current => current && current.filter(item => item.id !== server.id));
        requestAnimationFrame(() => add.current?.focus());
      }} />;
  }
  return <Section aria-label="MCP servers" id="mcp-servers" tabIndex={-1} className="scroll-mt-lg">
    <div className="flex items-center justify-between gap-md">
      <div className="min-w-0 grow">
        <h2 className="text-body font-semibold max-summary:text-label">MCP servers</h2>
        <p className="mt-xs text-label text-muted-foreground max-summary:text-eyebrow">Set access per fleet.</p>
      </div>
      {rows && <Button aria-label="Add MCP server" ref={add} id={prefix + "-add"} onClick={() => create()}><PlusIcon aria-hidden="true" /><span>Add<span className="max-summary:hidden"> MCP server</span></span></Button>}
    </div>
    {rows === null ? <div role="alert">MCP servers unavailable. <Button variant="ghost" onClick={() => router.refresh()}>Retry</Button></div>
      : <DashboardPanel padding="none" className="overflow-clip border-border-subtle">
        {items.length === 0 ? <div className="p-xl"><strong className="text-label">No MCP servers yet.</strong>
          <p className="mt-xs text-label text-muted-foreground">Add a remote HTTPS server to make its tools available to your fleets.</p></div>
          : <>
            {!matches.size && <p className="p-xl text-label text-muted-foreground">No matching MCP servers</p>}
            <ul className="divide-y divide-border-subtle">{items.map(item =>
              "server" in item ? row(item.server, !matches.has(item), item.provider, item.signIn) :
                <HostedMcpConnection onToken={item.entry.mcp?.token && !item.entry.connected ? () => create(presets.find(p => p.id === item.entry.id)) : undefined}
                  tokenId={prefix + "-" + item.entry.display_name} key={item.entry.id} hidden={!matches.has(item)} workspace={workspace} entry={item.entry} />)}</ul>
          </>}
      </DashboardPanel>}
    {editor && <Suspense fallback={<output>Opening server settings…</output>}><ServerEditor presets={presets} canReconnect={editor !== "new" && hosted.some(entry => entry.id === editor.slug && entry.configured)} initialPreset={editor === "new" ? initialPreset : undefined} managed={editor !== "new" && hosted.some(entry => entry.id === editor.slug && entry.id === editor.secret_name)} server={editor === "new" ? null : editor} servers={rows ?? []} workspace={workspace}
      close={() => setEditor(null)} restoreFocus={event => {
        const target = editorReturnFocus.current && document.getElementById(editorReturnFocus.current);
        if (target) {
          event.preventDefault();
          target.focus();
          editorReturnFocus.current = null;
        }
      }} saved={server => {clear(); editorReturnFocus.current = prefix + server.id; update(server); setEditor(null); router.refresh();}} /></Suspense>}
  </Section>;
}
