"use client";

import { Alert, Button, Checkbox, Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle, Input, Label } from "@agentsfleet/design-system";
import { useRouter } from "next/navigation";
import { useEffect, useId, useRef, useState, useTransition, type FormEvent } from "react";
import type { McpServer, McpSettings } from "@/lib/api/mcp-servers";
import { addMcpServer, editMcpServer, mcpSecretNames } from "../mcp-actions";
import { HostedSignIn } from "./HostedMcpConnection";
import { failure } from "./mcp-errors";

type Props = {managed?: boolean; workspace: string; servers: McpServer[]; server: McpServer | null;
  saved: (server: McpServer) => void; close: () => void; restoreFocus: (event: Event) => void};
const selectStyle = "min-h-11 w-full rounded-control border border-border bg-background px-lg py-sm text-label text-foreground max-summary:text-base focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring";

function suggestedSlug(name: string, servers: McpServer[]) {
  const stem = name.normalize("NFKD").toLowerCase().replace(/\p{Mark}/gu, "").replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "").slice(0, 32).replace(/-$/, "") || "mcp-server";
  let value = stem;
  for (let n = 2; servers.some(server => server.slug === value); n++) {
    const suffix = `-${n}`;
    value = stem.slice(0, 32 - suffix.length).replace(/-$/, "") + suffix;
  }
  return value;
}

function settings(server: McpServer | null): McpSettings {
  return {display_name: server?.display_name ?? "", endpoint_url: server?.endpoint_url ?? "", auth_kind: server?.auth_kind ?? "none",
    secret_name: server?.secret_name ?? null, auth_header: server?.auth_header ?? null, enabled: server?.enabled ?? true};
}

export function McpServerEditor({workspace, servers, server, saved, close, restoreFocus, managed = false}: Props) {
  const router = useRouter();
  const id = useId();
  const advanced = useRef<HTMLDetailsElement>(null);
  const [base, setBase] = useState(server);
  const [draft, setDraft] = useState(() => settings(server));
  const [slug, setSlug] = useState<string | null>(server?.slug ?? null);
  const [error, setError] = useState("");
  const [stale, setStale] = useState(false);
  const [pending, start] = useTransition();
  const current = servers.find(row => row.id === base?.id);
  const value = slug ?? suggestedSlug(draft.display_name, servers);
  const usesSecret = !managed && draft.auth_kind !== "none";
  const [secrets, setSecrets] = useState<string[] | null>();
  const requested = useRef(false);
  const needsSecrets = usesSecret && secrets === undefined;
  const missingSecret = usesSecret && (!draft.secret_name || !secrets?.includes(draft.secret_name));
  useEffect(() => {
    if (!needsSecrets || requested.current) return;
    requested.current = true;
    void mcpSecretNames(workspace).then(setSecrets, () => setSecrets(null));
  }, [needsSecrets, workspace]);

  function reloadSecrets() {
    requested.current = false;
    setSecrets(undefined);
  }

  function fieldError(message: string, field: string) {
    setError(message);
    if (field === "slug" && advanced.current) advanced.current.open = true;
    requestAnimationFrame(() => document.getElementById(id + field)?.focus());
  }

  function loadCurrent() {
    if (!current || current.etag === base?.etag) {
      router.refresh();
      return;
    }
    setBase(current); setDraft(settings(current)); setSlug(current.slug); setError(""); setStale(false);
    document.getElementById(id + "name")?.focus();
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    if (pending || stale) return;
    const endpoint = URL.canParse(draft.endpoint_url) ? new URL(draft.endpoint_url) : null;
    if (!endpoint || endpoint.protocol !== "https:" || endpoint.username || endpoint.password) {
      fieldError("Enter a public HTTPS endpoint without credentials.", "url");
      return;
    }
    const data: McpSettings = {...draft, display_name: draft.display_name.trim(), endpoint_url: draft.endpoint_url.trim(),
      secret_name: usesSecret ? draft.secret_name : null, auth_header: draft.auth_kind === "header_secret" ? draft.auth_header?.trim() ?? null : null};
    if (data.auth_kind === "header_secret" && !data.auth_header) {fieldError("Enter the header name.", "header"); return;}
    if (!data.display_name) {fieldError("Enter a display name.", "name"); return;}
    if (missingSecret) return;
    setError("");
    start(async () => {
      try {
        const result = base ? await editMcpServer(workspace, base.id, base.etag, managed ? {display_name: data.display_name, enabled: data.enabled} : data) : await addMcpServer(workspace, {...data, slug: value});
        if (result.ok) {saved(result.data); return;}
        if (result.status === 412 || result.status === 428) {
          setStale(true); setError("This server changed while you were editing. Load the current settings before saving."); router.refresh();
        } else if (result.errorCode === "UZ-MCP-002") fieldError(failure(result), "slug");
        else if (result.errorCode === "UZ-MCP-003") fieldError(failure(result), "url");
        else if (result.errorCode === "UZ-MCP-004") {fieldError(failure(result), "secret"); reloadSecrets();}
        else setError(failure(result));
      } catch {setError("Couldn’t save the server. Try again.");}
    });
  }

  return <Dialog open onOpenChange={open => {if (!open && !pending) close();}}>
    <DialogContent size="wide" className="ph-no-capture ph-no-record max-w-dialog" aria-describedby={undefined} closeDisabled={pending} onCloseAutoFocus={restoreFocus}>
      <DialogHeader><DialogTitle>{base ? "Edit MCP server" : "Add MCP server"}</DialogTitle></DialogHeader>
      <form className="grid min-w-0 gap-xl" onSubmit={submit}>
        <div className="grid gap-sm"><Label htmlFor={id + "name"}>Display name</Label>
          <Input id={id + "name"} required maxLength={128} value={draft.display_name} onChange={e => setDraft({...draft, display_name: e.target.value})} /></div>
        <div className="grid gap-sm"><Label htmlFor={id + "url"}>Endpoint URL</Label>
          <Input id={id + "url"} type="url" readOnly={managed} required maxLength={2048} className="font-mono" placeholder="https://"
            value={draft.endpoint_url} onChange={e => setDraft({...draft, endpoint_url: e.target.value})} /></div>
        {managed && base ? <div className="flex flex-wrap items-center justify-between gap-md">
          <span className="text-label text-muted-foreground">Authentication · Browser sign-in</span>
          <HostedSignIn workspace={workspace} provider={base.slug} label="Sign in again" />
        </div> : <><div className="grid gap-sm"><Label htmlFor={id + "auth"}>Authentication</Label>
          <select aria-describedby={id + "auth-hint"} className={selectStyle} id={id + "auth"} value={draft.auth_kind}
            onChange={e => setDraft({...draft, auth_kind: e.target.value as McpSettings["auth_kind"]})}>
            <option value="none">No authentication</option><option value="bearer_secret">Bearer token</option><option value="header_secret">Custom header</option>
          </select>
          <p id={id + "auth-hint"} className="text-label text-muted-foreground">{draft.auth_kind === "none" ? "Use for servers that allow access without credentials."
            : draft.auth_kind === "bearer_secret" ? "Select a saved token or API key accepted by this server."
            : "Use the header name from the server’s setup guide and select its saved secret."}</p></div>
        {draft.auth_kind === "header_secret" && <div className="grid gap-sm"><Label htmlFor={id + "header"}>Header name</Label>
          <Input id={id + "header"} className="font-mono" required placeholder="X-API-Key"
            value={draft.auth_header ?? ""} onChange={e => setDraft({...draft, auth_header: e.target.value})} /></div>}
        {usesSecret && <div className="grid gap-sm"><Label htmlFor={id + "secret"}>Workspace secret</Label>
          <select id={id + "secret"} className={selectStyle + " font-mono"} required value={draft.secret_name ?? ""}
            onChange={e => setDraft({...draft, secret_name: e.target.value})}>
            <option value="">{secrets === undefined ? "Loading secrets…" : "Choose a secret"}</option>{secrets?.map(secret => <option key={secret}>{secret}</option>)}</select>
          {secrets === null && <Button type="button" variant="ghost" onClick={reloadSecrets}>Retry loading secrets</Button>}
          {secrets !== undefined && !secrets?.length && <a className="inline-flex min-h-11 items-center text-label text-primary underline" href={`/w/${workspace}/secrets`}>
            {secrets ? "Add a workspace secret" : "Check workspace secrets"}</a>}</div>}</>}
        <details ref={advanced} className="border-y border-border-subtle">
          <summary className="cursor-pointer py-md text-label font-medium leading-6 pointer-coarse:min-h-11">Advanced</summary>
          <div className="grid gap-sm pb-lg"><Label htmlFor={id + "slug"}>Slug</Label>
            <Input id={id + "slug"} className="font-mono" required pattern="[a-z0-9\-]{1,32}" maxLength={32}
              readOnly={!!base} value={value} onChange={e => setSlug(e.target.value)} /></div></details>
        <Label htmlFor={id + "enabled"} className="flex min-h-11 cursor-pointer items-center gap-md">
          <Checkbox id={id + "enabled"} className="data-[state=unchecked]:border-muted-foreground" checked={draft.enabled} onCheckedChange={checked => setDraft({...draft, enabled: checked === true})} />
          Enable for all fleets</Label>
        {error && <Alert variant="warning" className="block text-label">{error}
          {stale && <Button type="button" variant="outline" className="mt-md block" onClick={loadCurrent}>
            {current && current.etag !== base?.etag ? "Load current settings" : "Refresh current settings"}</Button>}</Alert>}
        <DialogFooter><Button type="button" variant="ghost" disabled={pending} onClick={close}>Cancel</Button>
          <Button type="submit" disabled={pending || stale || missingSecret}>
            {base ? "Save changes" : "Add MCP server"}</Button></DialogFooter>
      </form>
    </DialogContent>
  </Dialog>;
}
