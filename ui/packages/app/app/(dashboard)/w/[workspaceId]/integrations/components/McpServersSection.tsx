"use client";

import { Button, DashboardPanel, Section } from "@agentsfleet/design-system";
import { lazy, Suspense, useId, useRef, useState } from "react";
import { useRouter } from "next/navigation";
import { PlusIcon } from "@phosphor-icons/react/ssr";
import type { ConnectorCatalogEntry } from "@/lib/api/connectors";
import { HostedMcpConnection } from "./HostedMcpConnection";
import { McpServerRow } from "./McpServerRow";
import type { McpServer } from "@/lib/api/mcp-servers";

type Props = {hosted?: ConnectorCatalogEntry[]; workspace: string; servers: McpServer[] | null; secrets: string[] | null};
const ServerEditor = lazy(() => import("./McpServerEditor").then(module => ({default: module.McpServerEditor})));

export function McpServersSection({workspace, servers, secrets, hosted = []}: Props) {
  const router = useRouter();
  const [rows, setRows] = useState(servers);
  const [snapshot, setSnapshot] = useState(servers);
  if (servers !== snapshot) { setSnapshot(servers); setRows(servers); }
  const prefix = useId();
  const add = useRef<HTMLButtonElement>(null);
  const editorReturnFocus = useRef<string | null>(null);
  const [editor, setEditor] = useState<McpServer | "new" | null>(null);
  const update = (server: McpServer) => setRows(current => current && (
    current.some(row => row.id === server.id) ? current.map(row => row.id === server.id ? server : row) : [...current, server]));
  function row(server: McpServer, provider?: string) {
    const actionId = prefix + server.id;
    return <McpServerRow key={server.id} actionId={actionId} server={server} workspace={workspace} provider={provider}
      edit={() => {editorReturnFocus.current = actionId + "-edit"; setEditor(server);}}
      remove={() => {
        setRows(current => current && current.filter(item => item.id !== server.id));
        requestAnimationFrame(() => add.current?.focus());
      }} />;
  }
  return <Section aria-label="MCP servers">
    <div className="flex flex-wrap items-center justify-between gap-lg">
      <div className="min-w-0 basis-72 grow">
        <h2 className="text-body font-semibold">MCP servers</h2>
        <p className="mt-xs text-label text-muted-foreground">Enabled servers are available to every fleet in this workspace, even when Allow all is off.</p>
      </div>
      {rows && <Button ref={add} id={prefix + "-add"} onClick={() => {editorReturnFocus.current = prefix + "-add"; setEditor("new");}}><PlusIcon aria-hidden="true" />Add MCP server</Button>}
    </div>
    {rows === null ? <div role="alert">MCP servers unavailable. <Button variant="ghost" onClick={() => router.refresh()}>Retry</Button></div>
      : <DashboardPanel padding="none" className="bg-transparent">
        {rows.length === 0 && hosted.length === 0 ? <div className="p-xl"><strong className="text-label">No MCP servers yet.</strong>
          <p className="mt-xs text-label text-muted-foreground">Add a remote HTTPS server to make its tools available to your fleets.</p></div>
          : <ul className="divide-y divide-border">{hosted.map(entry => {
            const server = rows.find(item => item.slug === entry.id && item.secret_name === entry.id);
            return entry.connected && server ? row(server, entry.id) : <HostedMcpConnection key={entry.id} workspace={workspace} entry={entry} />;
          })}
          {rows.filter(item => !hosted.some(entry => item.slug === entry.id && item.secret_name === entry.id)).map(server => row(server))}</ul>}
      </DashboardPanel>}
    {editor && <Suspense fallback={<output>Opening server settings…</output>}><ServerEditor managed={editor !== "new" && hosted.some(entry => entry.id === editor.slug && entry.id === editor.secret_name)} server={editor === "new" ? null : editor} servers={rows ?? []} secrets={secrets} workspace={workspace}
      close={() => setEditor(null)} restoreFocus={event => {
        const target = editorReturnFocus.current && document.getElementById(editorReturnFocus.current);
        if (target) {
          event.preventDefault();
          target.focus();
          editorReturnFocus.current = null;
        }
      }} saved={server => {editorReturnFocus.current = prefix + server.id; update(server); setEditor(null); router.refresh();}} /></Suspense>}
  </Section>;
}
