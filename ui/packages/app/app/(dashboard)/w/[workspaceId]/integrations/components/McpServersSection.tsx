"use client";

import { Button, ConfirmDialog, DashboardPanel, Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle, Input, Section } from "@agentsfleet/design-system";
import { useOptimistic, useState, useTransition } from "react";
import { useRouter } from "next/navigation";
import type { ActionResult } from "@/lib/actions/with-token";
import type { McpServer, McpSettings } from "@/lib/api/mcp-servers";
import { addMcpServer, editMcpServer, removeMcpServer, testMcpServer } from "../mcp-actions";

type Props = {workspace: string; servers: McpServer[] | null; secrets: string[] | null};
type Failure = Extract<ActionResult<unknown>, {ok: false}>;
const errors: Record<string, string> = {
  "UZ-MCP-001": "Check the server settings.",
  "UZ-MCP-002": "This slug is already in use.",
  "UZ-MCP-003": "Use a public HTTPS endpoint.",
  "UZ-MCP-004": "Choose an available workspace secret.",
  "UZ-MCP-005": "Connection failed. Check the endpoint and retry.",
};
function failure(result: Failure) {
  if (result.status === 412 || result.status === 428) return "This server changed. Reopen its settings to use the latest version.";
  return result.errorCode && errors[result.errorCode] ? `${errors[result.errorCode]} (${result.errorCode})` : "Couldn’t complete the request. Try again.";
}
function suggest(name: string, servers: McpServer[]) {
  const base = name.normalize("NFKD").toLowerCase().replace(/[\u0300-\u036f]/g, "").replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0,32) || "mcp-server";
  let value = base;
  for (let n = 2; servers.some(server => server.slug === value); n++) {
    const suffix = `-${n}`;
    value = base.slice(0, 32 - suffix.length) + suffix;
  }
  return value;
}
export function McpServersSection({workspace, servers, secrets}: Props) {
  const router = useRouter();
  const [rows, setRows] = useState(servers);
  const [snapshot, setSnapshot] = useState(servers);
  if (servers !== snapshot) { setSnapshot(servers); setRows(servers); }
  const [editor, setEditor] = useState<McpServer | "new" | null>(null);
  const update = (server: McpServer) => setRows(current =>
    current?.some(row => row.id === server.id) ? current.map(row => row.id === server.id ? server : row) : [...(current ?? []), server]);
  return <Section aria-label="MCP servers">
    <div className="flex items-center justify-between gap-md"><h2 className="font-semibold">MCP servers</h2>
      {rows && <Button onClick={() => setEditor("new")}>Add MCP server</Button>}</div>
    {rows === null ? <div role="alert">MCP servers unavailable. <Button variant="ghost" onClick={() => router.refresh()}>Retry</Button></div>
      : rows.length === 0 ? <p className="text-muted-foreground">No MCP servers yet.</p>
      : <DashboardPanel padding="none"><ul className="divide-y divide-border">{rows.map(server =>
        <ServerRow key={server.id} server={server} workspace={workspace} edit={() => setEditor(server)} update={update}
          remove={() => setRows(current => current?.filter(row => row.id !== server.id) ?? null)} />)}</ul></DashboardPanel>}
    {editor && <ServerEditor server={editor === "new" ? null : editor} servers={rows ?? []} secrets={secrets} workspace={workspace}
      close={() => setEditor(null)} saved={server => {update(server); setEditor(null); router.refresh();}} />}
  </Section>;
}

function ServerRow({server, workspace, edit, update, remove}: {server: McpServer; workspace: string; edit: () => void;
  update: (server: McpServer) => void; remove: () => void}) {
  const router = useRouter();
  const [pending, start] = useTransition();
  const [enabled, toggle] = useOptimistic(server.enabled);
  const [error, setError] = useState("");
  const [deleting, setDeleting] = useState(false);
  const status = server.last_probe_error ? "Connection failed" : server.last_probed_at ? "Connected" : "Not connected";
  function run(action: "toggle" | "probe") {
    start(async () => {
      setError("");
      try {
        if (action === "toggle") {
          toggle(!server.enabled);
          const result = await editMcpServer(workspace, server.id, server.etag, {enabled: !server.enabled});
          if (result.ok) update(result.data); else setError(failure(result));
        } else {
          const result = await testMcpServer(workspace, server.id);
          if (!result.ok) setError(failure(result));
          else if (!result.data.connected) setError("Connection failed.");
        }
      } catch { setError("Request interrupted. Check the server and retry."); }
      router.refresh();
    });
  }
  return <li aria-label={server.display_name} className="flex flex-wrap items-center gap-md p-lg">
    <div className="min-w-0 flex-1"><strong className="wrap-anywhere">{server.display_name}</strong><p className="text-label text-muted-foreground">{status}</p></div>
    <div className="flex flex-wrap items-center gap-sm">
      <Button variant="ghost" role="switch" aria-checked={enabled} aria-label={`Enable ${server.display_name}`} disabled={pending} onClick={() => run("toggle")}>{enabled ? "Enabled" : "Disabled"}</Button>
      <Button variant="ghost" disabled={pending} onClick={edit}>Edit</Button>
      <Button variant="outline" disabled={pending} onClick={() => run("probe")}>{server.last_probe_error ? "Retry" : "Test connection"}</Button>
      <Button variant="ghost" disabled={pending} onClick={() => {setError(""); setDeleting(true);}}>Delete</Button>
    </div>
    {error && !deleting && <p role="alert" className="basis-full text-destructive">{error}</p>}
    <ConfirmDialog open={deleting} onOpenChange={setDeleting} title="Delete MCP server?" description={`Remove ${server.display_name} from this workspace?`}
      intent="destructive" confirmLabel="Delete server" errorMessage={error} onError={() => setError("Couldn’t delete the server.")}
      onConfirm={async () => {const result = await removeMcpServer(workspace, server.id);
        if (!result.ok) {setError(failure(result)); return;} remove(); router.refresh();}} />
  </li>;
}

function ServerEditor({workspace, secrets, servers, server, saved, close}: Omit<Props,"servers"> & {servers: McpServer[]; server: McpServer | null;
  saved: (row: McpServer) => void; close: () => void}) {
  const router = useRouter();
  const [name, setName] = useState(server?.display_name ?? "");
  const [slug, setSlug] = useState<string | null>(server?.slug ?? null);
  const [kind, setKind] = useState<McpSettings["auth_kind"]>(server?.auth_kind ?? "none");
  const [error, setError] = useState("");
  const [pending, start] = useTransition();
  const [stale, setStale] = useState(false);
  const value = slug ?? suggest(name, servers);
  return <Dialog open onOpenChange={open => {if (!open && !pending) close();}}><DialogContent aria-describedby={undefined}>
    <DialogHeader><DialogTitle>{server ? "Edit MCP server" : "Add MCP server"}</DialogTitle></DialogHeader>
    <form className="grid gap-md" onSubmit={event => {
      event.preventDefault();
      const data = new FormData(event.currentTarget);
      const settings: McpSettings = {display_name: name.trim(), endpoint_url: String(data.get("url")).trim(), auth_kind: kind,
        secret_name: kind === "none" ? null : String(data.get("secret")), auth_header: kind === "header_secret" ? String(data.get("header")).trim() : null,
        enabled: server?.enabled ?? data.has("enabled")};
      start(async () => {
        try {
          const result = server ? await editMcpServer(workspace, server.id, server.etag, settings) : await addMcpServer(workspace, {...settings, slug: value});
          if (result.ok) saved(result.data);
          else {setError(failure(result)); if (result.status === 412 || result.status === 428) {setStale(true); router.refresh();}}
        } catch {setError("Couldn’t save the server. Try again.");}
      });
    }}>
      <label>Display name<Input required autoFocus maxLength={128} value={name} onChange={event => setName(event.target.value)} /></label>
      <label>Endpoint URL<Input required type="url" pattern="https://.+" maxLength={2048} name="url" defaultValue={server?.endpoint_url} /></label>
      <label>Authentication<select className="block w-full rounded-md border border-border bg-background p-sm" value={kind} onChange={event => setKind(event.target.value as typeof kind)}>
        <option value="none">No authentication</option><option value="bearer_secret">Bearer token</option><option value="header_secret">Custom header</option></select></label>
      {kind === "header_secret" && <label>Header name<Input required name="header" defaultValue={server?.auth_header ?? ""} /></label>}
      {kind !== "none" && <label>Workspace secret<select className="block w-full rounded-md border border-border bg-background p-sm" required name="secret" defaultValue={server?.secret_name ?? ""}>
        <option value="">Choose a secret</option>{secrets?.map(secret => <option key={secret}>{secret}</option>)}</select>
        {!secrets?.length && <a href={`/w/${workspace}/secrets`}>{secrets ? "Add a workspace secret" : "Check workspace secrets"}</a>}</label>}
      <details><summary>Advanced</summary><label>Slug<Input required pattern="[a-z0-9\-]{1,32}" maxLength={32} value={value}
        readOnly={!!server} onChange={event => setSlug(event.target.value)} /></label></details>
      {!server && <label><input type="checkbox" name="enabled" defaultChecked /> Enable for all fleets</label>}
      {error && <p role="alert">{error}</p>}
      <DialogFooter><Button type="button" variant="ghost" disabled={pending} onClick={close}>Cancel</Button>
        <Button type="submit" disabled={pending || stale || (kind !== "none" && !secrets?.length)}>{server ? "Save changes" : "Add server"}</Button></DialogFooter>
    </form>
  </DialogContent></Dialog>;
}
