"use client";

import { Alert, Button, Checkbox, Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle, Input, Label } from "@agentsfleet/design-system";
import { useRouter } from "next/navigation";
import { useId, useRef, useState, useTransition, type FormEvent } from "react";
import { sameMcpDestination } from "@/lib/api/mcp-destination";
import type { McpAuthKind, McpServer } from "@/lib/api/mcp-servers";
import { presetSettings, type McpFormSettings, type Preset } from "../mcp-presets";
import { addMcpServer, editMcpServer, type McpPatchInput } from "../mcp-actions";
import { HostedSignIn } from "./HostedMcpConnection";
import { failure } from "./mcp-errors";

type Props = {
  presets?: Preset[];
  canReconnect?: boolean;
  initialPreset?: Preset;
  managed?: boolean;
  workspace?: string;
  servers: McpServer[];
  server: McpServer | null;
  saved: (server: McpServer) => void;
  close: () => void;
  restoreFocus: (event: Event) => void;
};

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

function settings(server: McpServer | null): McpFormSettings {
  return {
    display_name: server?.display_name ?? "",
    endpoint_url: server?.endpoint_url ?? "",
    auth_kind: server?.auth_kind ?? "none",
    auth_header: server?.auth_header ?? null,
    enabled: server?.enabled ?? true,
  };
}

export function McpServerEditor({
  workspace,
  servers,
  server,
  saved,
  close,
  restoreFocus,
  initialPreset,
  presets = [],
  canReconnect = true,
  managed = false,
}: Props) {
  const router = useRouter();
  const id = useId();
  const advanced = useRef<HTMLDetailsElement>(null);
  const [base, setBase] = useState(server);
  const [preset, setPreset] = useState(initialPreset);
  const [draft, setDraft] = useState<McpFormSettings>(() => initialPreset ? presetSettings(initialPreset) : settings(server));
  const [credentialInput, setCredentialInput] = useState("");
  const custom = useRef({draft: settings(null), slug: null as string | null});
  const [slug, setSlug] = useState<string | null>(server?.slug ?? null);
  const [error, setError] = useState("");
  const [stale, setStale] = useState(false);
  const [pending, start] = useTransition();

  const current = servers.find(row => row.id === base?.id);
  const value = slug ?? suggestedSlug(draft.display_name, servers);
  const usesToken = !managed && draft.auth_kind !== "none";
  const canKeepSavedToken = usesToken && Boolean(base?.has_token) &&
    sameMcpDestination(base, draft.endpoint_url.trim(), draft.auth_kind, draft.auth_header);
  const missingToken = usesToken && !canKeepSavedToken && credentialInput.trim().length === 0;

  function handleClose() {
    setCredentialInput("");
    close();
  }

  function choosePreset(name: string) {
    const next = presets.find(item => item.name === name);
    if (!preset) custom.current = {draft, slug};
    setPreset(next);
    setDraft(next ? presetSettings(next) : custom.current.draft);
    setSlug(next ? null : custom.current.slug);
    setCredentialInput("");
    setError("");
  }

const AUTH_KINDS: readonly McpAuthKind[] = ["none", "bearer_secret", "header_secret"];
const isMcpAuthKind = (value: string): value is McpAuthKind =>
  AUTH_KINDS.some(kind => kind === value);

  function changeAuthKind(nextAuth: McpAuthKind) {
    setDraft({
      ...draft,
      auth_kind: nextAuth,
      auth_header: nextAuth === "header_secret" ? draft.auth_header : null,
    });
    setCredentialInput("");
    setError("");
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
    setBase(current);
    setDraft(settings(current));
    setCredentialInput("");
    setSlug(current.slug);
    setError("");
    setStale(false);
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
    const trimmedCredential = credentialInput.trim();
    const authHeader = draft.auth_kind === "header_secret" ? draft.auth_header?.trim() ?? null : null;
    if (draft.auth_kind === "header_secret" && !authHeader) {
      fieldError("Enter the header name.", "header");
      return;
    }
    const displayName = draft.display_name.trim();
    if (!displayName) {
      fieldError("Enter a display name.", "name");
      return;
    }
    if (usesToken && !canKeepSavedToken && trimmedCredential.length === 0) {
      fieldError(
        base?.has_token
          ? "Enter a token for the new endpoint or authentication settings."
          : draft.auth_kind === "header_secret"
            ? "Enter the header value."
            : "Enter a token or API key.",
        "credential",
      );
      return;
    }

    const payload: McpFormSettings & { credential?: string | null } = {
      display_name: displayName,
      endpoint_url: draft.endpoint_url.trim(),
      auth_kind: draft.auth_kind,
      auth_header: authHeader,
      enabled: draft.enabled,
      ...(draft.auth_kind === "none"
        ? {credential: null}
        : trimmedCredential.length > 0
          ? {credential: trimmedCredential}
          : {}),
    };

    setError("");
    start(async () => {
      try {
        const patch: McpPatchInput = managed ? {display_name: payload.display_name, enabled: payload.enabled} : payload;
        const result = base
          ? await editMcpServer(base.id, base.etag, patch, workspace)
          : await addMcpServer({...payload, slug: value}, workspace);
        if (result.ok) {
          setCredentialInput("");
          saved(result.data);
          return;
        }
        if (result.status === 412 || result.status === 428) {
          setStale(true);
          setError("This server changed while you were editing. Load the current settings before saving.");
          router.refresh();
        } else if (result.errorCode === "UZ-MCP-002") fieldError(failure(result), "slug");
        else if (result.errorCode === "UZ-MCP-003") fieldError(failure(result), "url");
        else if (result.errorCode === "UZ-MCP-004") fieldError(failure(result), "credential");
        else setError(failure(result));
      } catch {
        setError("Couldn’t save the server. Try again.");
      }
    });
  }

  const nameField = (
    <div className="grid gap-sm">
      <Label htmlFor={id + "name"}>Display name</Label>
      <Input
        id={id + "name"}
        required
        maxLength={128}
        value={draft.display_name}
        onChange={e => setDraft({...draft, display_name: e.target.value})}
      />
    </div>
  );

  const authHint = draft.auth_kind === "none"
    ? base?.has_token
      ? "Saving with no authentication removes the saved token."
      : "Use for servers that allow access without credentials."
    : draft.auth_kind === "bearer_secret"
      ? "Enter a token or API key accepted by this server."
      : "Use the header name from the server’s setup guide and enter its value.";

  const tokenLabel = draft.auth_kind === "header_secret" ? "Header value" : "Token or API key";
  const tokenPlaceholder = canKeepSavedToken
    ? "Leave blank to keep saved token"
    : draft.auth_kind === "header_secret"
      ? "Paste header value"
      : "Paste token or API key";
  const tokenHint = canKeepSavedToken
    ? "Leave blank to keep the saved token. Enter a replacement to rotate it."
    : base?.has_token
      ? "Enter a token for the new endpoint or authentication settings."
      : "Saved for your organization. The value is hidden after saving.";

  return (
    <Dialog
      open
      onOpenChange={open => {
        if (open || pending) return;
        handleClose();
      }}
    >
      <DialogContent
        size="wide"
        className="ph-no-capture ph-no-record max-w-dialog"
        aria-describedby={undefined}
        closeDisabled={pending}
        onCloseAutoFocus={restoreFocus}
      >
        <DialogHeader>
          <DialogTitle>{base ? "Edit MCP server" : "Add MCP server"}</DialogTitle>
        </DialogHeader>
        <form
          className="grid min-w-0 gap-xl"
          onSubmit={submit}
          onInvalidCapture={event => {
            if (event.target instanceof Node && advanced.current?.contains(event.target)) {
              advanced.current.open = true;
            }
          }}
        >
          {!base && presets.length > 0 && (
            <div className="grid gap-sm">
              <Label htmlFor={id + "preset"}>Quick setup</Label>
              <select
                id={id + "preset"}
                className={selectStyle}
                disabled={pending}
                value={preset?.name ?? ""}
                onChange={e => choosePreset(e.target.value)}
              >
                <option value="">Custom server</option>
                {presets.map(item => (
                  <option key={item.name} value={item.name}>
                    {item.name}{item.read_only ? " (read-only)" : ""}
                  </option>
                ))}
              </select>
            </div>
          )}

          {preset ? (
            <div id={id + "url"} tabIndex={-1} className="grid min-w-0 gap-sm rounded-control bg-muted p-lg text-label" aria-live="polite">
              <span className="font-mono wrap-anywhere">{preset.url}</span>
              <span className="font-medium">{preset.header ? "Custom header · " + preset.header : "Bearer token"}</span>
              <p className="text-muted-foreground">{preset.hint}</p>
            </div>
          ) : nameField}

          {!preset && (
            <div className="grid gap-sm">
              <Label htmlFor={id + "url"}>Endpoint URL</Label>
              <Input
                id={id + "url"}
                type="url"
                readOnly={managed}
                required
                maxLength={2048}
                className="font-mono"
                placeholder="https://"
                value={draft.endpoint_url}
                onChange={e => setDraft({...draft, endpoint_url: e.target.value})}
              />
            </div>
          )}

          {managed && base && (
            <div className="flex flex-wrap items-center justify-between gap-md">
              <span className="text-label text-muted-foreground">Authentication · Browser sign-in</span>
              {canReconnect && <HostedSignIn workspace={workspace} provider={base.slug} label="Sign in again" />}
            </div>
          )}

          {!managed && !preset && (
            <div className="grid gap-sm">
              <Label htmlFor={id + "auth"}>Authentication</Label>
              <select
                aria-describedby={id + "auth-hint"}
                className={selectStyle}
                id={id + "auth"}
                value={draft.auth_kind}
                onChange={e => {
                  if (isMcpAuthKind(e.target.value)) changeAuthKind(e.target.value);
                }}
              >
                <option value="none">No authentication</option>
                <option value="bearer_secret">Bearer token</option>
                <option value="header_secret">Custom header</option>
              </select>
              <p id={id + "auth-hint"} className="text-label text-muted-foreground">{authHint}</p>
            </div>
          )}

          {!managed && !preset && draft.auth_kind === "header_secret" && (
            <div className="grid gap-sm">
              <Label htmlFor={id + "header"}>Header name</Label>
              <Input
                id={id + "header"}
                className="font-mono"
                required
                placeholder="X-API-Key"
                value={draft.auth_header ?? ""}
                onChange={e => setDraft({...draft, auth_header: e.target.value})}
              />
            </div>
          )}

          {usesToken && (
            <div className="grid gap-sm">
              <Label htmlFor={id + "credential"}>{tokenLabel}</Label>
              <Input
                id={id + "credential"}
                type="password"
                className="font-mono ph-no-capture ph-no-record"
                autoComplete="off"
                spellCheck={false}
                required={!canKeepSavedToken}
                aria-describedby={id + "credential-hint"}
                placeholder={tokenPlaceholder}
                value={credentialInput}
                onChange={e => setCredentialInput(e.target.value)}
              />
              <p id={id + "credential-hint"} className="text-eyebrow leading-eyebrow text-text-dim">{tokenHint}</p>
            </div>
          )}

          <details ref={advanced} className="border-y border-border-subtle">
            <summary className="cursor-pointer py-md text-label font-medium leading-6 pointer-coarse:min-h-11">Advanced</summary>
            <div className="grid gap-sm pb-lg">
              {preset && nameField}
              <Label htmlFor={id + "slug"}>Slug</Label>
              <Input
                id={id + "slug"}
                className="font-mono"
                required
                pattern="[a-z0-9\-]{1,32}"
                maxLength={32}
                readOnly={!!base}
                value={value}
                onChange={e => setSlug(e.target.value)}
              />
            </div>
          </details>

          <Label htmlFor={id + "enabled"} className="flex min-h-11 cursor-pointer items-center gap-md">
            <Checkbox
              id={id + "enabled"}
              className="data-[state=unchecked]:border-muted-foreground"
              checked={draft.enabled}
              onCheckedChange={checked => setDraft({...draft, enabled: checked === true})}
            />
            Enable for fleets in all workspaces
          </Label>

          {error && (
            <Alert variant="warning" className="block text-label">
              {error}
              {stale && (
                <Button type="button" variant="outline" className="mt-md block" onClick={loadCurrent}>
                  {current && current.etag !== base?.etag ? "Load current settings" : "Refresh current settings"}
                </Button>
              )}
            </Alert>
          )}

          <DialogFooter>
            <Button type="button" variant="ghost" disabled={pending} onClick={handleClose}>Cancel</Button>
            <Button type="submit" disabled={pending || stale || missingToken}>
              {base ? "Save changes" : "Add MCP server"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
