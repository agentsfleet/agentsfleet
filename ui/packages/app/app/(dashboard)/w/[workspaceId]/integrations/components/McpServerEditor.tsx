"use client";

import { Alert, Button, Checkbox, Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle, Input, Label } from "@agentsfleet/design-system";
import { useRouter } from "next/navigation";
import { useEffect, useId, useRef, useState, useTransition, type FormEvent } from "react";
import type { McpServer, McpSettings } from "@/lib/api/mcp-servers";
import AddSecretFormDynamic from "@/components/domain/shared/dialogs/AddSecretFormDynamic";
import { presetSettings, type Preset } from "../mcp-presets";
import { addMcpServer, editMcpServer, mcpSecretNames } from "../mcp-actions";
import { HostedSignIn } from "./HostedMcpConnection";
import { failure } from "./mcp-errors";
import { isCorrectable } from "@/lib/api/refusal";

type Props = {presets?: Preset[]; canReconnect?: boolean; initialPreset?: Preset; managed?: boolean; workspace: string; servers: McpServer[]; server: McpServer | null;
  saved: (server: McpServer) => void; close: () => void; restoreFocus: (event: Event) => void};
const selectStyle = "min-h-11 w-full rounded-control border border-border bg-background px-lg py-sm text-label text-foreground max-summary:text-base focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring";

// Keeps a suggested slug short enough to be taken. The person can type any
// slug, and the server decides.
const SUGGESTED_SLUG_CHARS = 32;

function suggestedSlug(name: string, servers: McpServer[]) {
  const stem = name.normalize("NFKD").toLowerCase().replace(/\p{Mark}/gu, "").replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "").slice(0, SUGGESTED_SLUG_CHARS).replace(/-$/, "") || "mcp-server";
  let value = stem;
  for (let n = 2; servers.some(server => server.slug === value); n++) {
    const suffix = `-${n}`;
    value = stem.slice(0, SUGGESTED_SLUG_CHARS - suffix.length).replace(/-$/, "") + suffix;
  }
  return value;
}

function settings(server: McpServer | null): McpSettings {
  return {display_name: server?.display_name ?? "", endpoint_url: server?.endpoint_url ?? "", auth_kind: server?.auth_kind ?? "none",
    secret_name: server?.secret_name ?? null, auth_header: server?.auth_header ?? null, enabled: server?.enabled ?? true};
}

export function McpServerEditor({workspace, servers, server, saved, close, restoreFocus, initialPreset, presets = [], canReconnect = true, managed = false}: Props) {
  const router = useRouter();
  const id = useId();
  const advanced = useRef<HTMLDetailsElement>(null);
  const [base, setBase] = useState(server);
  const [preset, setPreset] = useState(initialPreset);
  const [draft, setDraft] = useState(() => initialPreset ? presetSettings(initialPreset) : settings(server));
  const custom = useRef({draft: settings(null), slug: null as string | null});
  const [slug, setSlug] = useState<string | null>(server?.slug ?? null);
  const [error, setError] = useState("");
  const [stale, setStale] = useState(false);
  const [pending, start] = useTransition();
  const current = servers.find(row => row.id === base?.id);
  const value = slug ?? suggestedSlug(draft.display_name, servers);
  const usesSecret = !managed && draft.auth_kind !== "none";
  const [addingSecret, setAddingSecret] = useState<NonNullable<Awaited<ReturnType<typeof mcpSecretNames>>> | null>(null);
  const [savingSecret, setSavingSecret] = useState(false);
  const [tokens, setTokens] = useState<Awaited<ReturnType<typeof mcpSecretNames>>>();
  const host = URL.canParse(draft.endpoint_url) ? new URL(draft.endpoint_url).hostname.replace(/\.$/, "") : "";
  const secrets = tokens?.filter(entry => !entry.host || entry.host === host).map(entry => entry.name);
  const requested = useRef(false);
  const needsSecrets = usesSecret && tokens === undefined;
  const missingSecret = usesSecret && (!draft.secret_name || !secrets?.includes(draft.secret_name));
  useEffect(() => {
    if (!needsSecrets || requested.current) return;
    requested.current = true;
    void mcpSecretNames(workspace).then(setTokens, () => setTokens(null));
  }, [needsSecrets, workspace]);

  function reloadSecrets() {
    requested.current = false;
    setTokens(undefined);
  }

  function choosePreset(name: string) {
    const next = presets.find(item => item.name === name);
    if (!preset) custom.current = {draft: {...draft, secret_name: null}, slug};
    setPreset(next);
    setDraft(next ? presetSettings(next) : custom.current.draft);
    setSlug(next ? null : custom.current.slug);
    setError("");
  }

  function returnToServer() {
    setAddingSecret(null);
    requestAnimationFrame(() => document.getElementById(id + "secret")?.focus());
  }

  function fieldError(message: string, field: string) {
    setError(message);
    if ((field === "slug" || (field === "name" && preset)) && advanced.current) advanced.current.open = true;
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
    if (pending || stale || addingSecret) return;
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
        else {
          setError(failure(result));
          // A refused slug sits in the closed section the message points to.
          if (slug !== null && !base && isCorrectable(result.errorCode) && advanced.current) advanced.current.open = true;
        }
      } catch {setError("Couldn’t save the server. Try again.");}
    });
  }

  const nameField = <div className="grid gap-sm"><Label htmlFor={id + "name"}>Display name</Label>
    <Input id={id + "name"} required value={draft.display_name} onChange={e => setDraft({...draft, display_name: e.target.value})} /></div>;
  return <Dialog open onOpenChange={open => {
    if (open || pending || savingSecret) return;
    if (addingSecret) returnToServer(); else close();
  }}>
    <DialogContent size="wide" className="ph-no-capture ph-no-record max-w-dialog" aria-describedby={undefined} closeDisabled={pending || savingSecret} onCloseAutoFocus={restoreFocus}>
      <DialogHeader><DialogTitle>{addingSecret ? "Add secret" : base ? "Edit MCP server" : "Add MCP server"}</DialogTitle></DialogHeader>
      {addingSecret ? <>
        <p tabIndex={-1} ref={node => {node?.focus();}} className="mb-lg text-label text-muted-foreground">
          Save an API token for MCP servers only. The secret stays saved if you cancel server setup.
        </p>
        <AddSecretFormDynamic workspaceId={workspace} mcpOnly initialName={preset ? preset.id + "-token" : ""}
          onPendingChange={setSavingSecret} onCancel={returnToServer} onDone={name => {
            setDraft({...draft, secret_name: name});
            setTokens([...addingSecret, {name, host: null}]);
            setError("");
            returnToServer();
          }} />
      </> : <form className="grid min-w-0 gap-xl" onSubmit={submit} onInvalidCapture={event => {
        if (advanced.current?.contains(event.target as Node)) advanced.current.open = true;
      }}>
        {!base && presets.length > 0 && <div className="grid gap-sm"><Label htmlFor={id + "preset"}>Quick setup</Label>
          <select id={id + "preset"} className={selectStyle} disabled={pending} value={preset?.name ?? ""} onChange={e => choosePreset(e.target.value)}>
            <option value="">Custom server</option>
            {presets.map(item => <option key={item.name} value={item.name}>{item.name}{item.read_only ? " (read-only)" : ""}</option>)}
          </select>
        </div>}
        {preset ? <div id={id + "url"} tabIndex={-1} className="grid min-w-0 gap-sm rounded-control bg-muted p-lg text-label" aria-live="polite">
          <span className="font-mono wrap-anywhere">{preset.url}</span>
          <span className="font-medium">{preset.header ? "Custom header · " + preset.header : "Bearer token"}</span>
          <p className="text-muted-foreground">{preset.hint}</p>
        </div> : nameField}
        {!preset && <div className="grid gap-sm"><Label htmlFor={id + "url"}>Endpoint URL</Label>
          <Input id={id + "url"} type="url" readOnly={managed} required className="font-mono" placeholder="https://"
            value={draft.endpoint_url} onChange={e => setDraft({...draft, endpoint_url: e.target.value, secret_name: null})} /></div>}
        {managed && base && <div className="flex flex-wrap items-center justify-between gap-md">
          <span className="text-label text-muted-foreground">Authentication · Browser sign-in</span>
          {canReconnect && <HostedSignIn workspace={workspace} provider={base.slug} label="Sign in again" />}
        </div>}
        {!managed && !preset && <div className="grid gap-sm"><Label htmlFor={id + "auth"}>Authentication</Label>
          <select aria-describedby={id + "auth-hint"} className={selectStyle} id={id + "auth"} value={draft.auth_kind}
            onChange={e => setDraft({...draft, auth_kind: e.target.value as McpSettings["auth_kind"]})}>
            <option value="none">No authentication</option><option value="bearer_secret">Bearer token</option><option value="header_secret">Custom header</option>
          </select>
          <p id={id + "auth-hint"} className="text-label text-muted-foreground">{draft.auth_kind === "none" ? "Use for servers that allow access without credentials."
            : draft.auth_kind === "bearer_secret" ? "Select a saved token or API key accepted by this server."
            : "Use the header name from the server’s setup guide and select its saved secret."}</p></div>}
        {!managed && !preset && draft.auth_kind === "header_secret" && <div className="grid gap-sm"><Label htmlFor={id + "header"}>Header name</Label>
          <Input id={id + "header"} className="font-mono" required placeholder="X-API-Key"
            value={draft.auth_header ?? ""} onChange={e => setDraft({...draft, auth_header: e.target.value})} /></div>}
        {usesSecret && <div className="grid gap-sm"><Label htmlFor={id + "secret"}>Workspace secret</Label>
          <select id={id + "secret"} className={selectStyle + " font-mono"} required value={draft.secret_name ?? ""}
            onChange={e => setDraft({...draft, secret_name: e.target.value})}>
            <option value="">{needsSecrets ? "Loading secrets…" : !secrets?.length ? "No matching tokens" : "Choose a secret"}</option>{secrets?.map(secret => <option key={secret}>{secret}</option>)}</select>
          {tokens === null ? <><Button type="button" variant="ghost" onClick={reloadSecrets}>Retry loading secrets</Button>
            <a className="inline-flex min-h-11 items-center text-label text-primary underline" href={`/w/${workspace}/secrets`}>Check workspace secrets</a></>
            : tokens && <Button type="button" variant="outline" disabled={pending} onClick={() => setAddingSecret(tokens)}>Add a workspace secret</Button>}
          {tokens && draft.secret_name && missingSecret && <p role="alert" className="text-label text-destructive">Choose an API token for this host or an MCP-only token.</p>}
        </div>}
        <details ref={advanced} className="border-y border-border-subtle">
          <summary className="cursor-pointer py-md text-label font-medium leading-6 pointer-coarse:min-h-11">Advanced</summary>
          <div className="grid gap-sm pb-lg">{preset && nameField}<Label htmlFor={id + "slug"}>Slug</Label>
            <Input id={id + "slug"} className="font-mono" required readOnly={!!base} value={value} onChange={e => setSlug(e.target.value)} /></div></details>
        <Label htmlFor={id + "enabled"} className="flex min-h-11 cursor-pointer items-center gap-md">
          <Checkbox id={id + "enabled"} className="data-[state=unchecked]:border-muted-foreground" checked={draft.enabled} onCheckedChange={checked => setDraft({...draft, enabled: checked === true})} />
          Enable for all fleets</Label>
        {error && <Alert variant="warning" className="block text-label">{error}
          {stale && <Button type="button" variant="outline" className="mt-md block" onClick={loadCurrent}>
            {current && current.etag !== base?.etag ? "Load current settings" : "Refresh current settings"}</Button>}</Alert>}
        <DialogFooter><Button type="button" variant="ghost" disabled={pending} onClick={close}>Cancel</Button>
          <Button type="submit" disabled={pending || stale || missingSecret}>
            {base ? "Save changes" : "Add MCP server"}</Button></DialogFooter>
      </form>}
    </DialogContent>
  </Dialog>;
}
