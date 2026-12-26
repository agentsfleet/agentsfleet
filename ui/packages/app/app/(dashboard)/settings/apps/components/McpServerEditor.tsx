"use client";

import { Alert, Button, Checkbox, Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle, Input, Label } from "@agentsfleet/design-system";
import { useRouter } from "next/navigation";
import { useId, useRef, useState, useTransition, type FormEvent } from "react";
import { sameMcpDestination } from "@/lib/api/mcp-destination";
import type { McpAuthKind, McpServer } from "@/lib/api/mcp-servers";
import { presetSettings, type McpFormSettings, type Preset } from "../mcp-presets";
import { addMcpServer, editMcpServer, type McpPatchInput } from "../mcp-actions";
import { DisplayNameField, McpServerFormFields } from "./McpServerFormFields";
import { isCorrectable } from "@/lib/api/refusal";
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

type CustomDraftRef = {
  draft: McpFormSettings;
  slug: string | null;
};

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
  const custom = useRef<CustomDraftRef>({draft: settings(null), slug: null});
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

  function changeDisplayName(display_name: string) {
    setDraft({...draft, display_name});
  }

  function changeDestination(next: McpFormSettings) {
    if (credentialInput && !sameMcpDestination(draft, next.endpoint_url, next.auth_kind, next.auth_header)) {
      setCredentialInput("");
      setError("The destination changed. Enter the credential again.");
    }
    setDraft(next);
  }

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
        else {
          setError(failure(result));
          // A refused slug sits in the closed section the message points to.
          if (slug !== null && !base && isCorrectable(result.errorCode) && advanced.current) advanced.current.open = true;
        }
      } catch {
        setError("Couldn’t save the server. Try again.");
      }
    });
  }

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
          <McpServerFormFields
            id={id}
            base={base}
            preset={preset}
            presets={presets}
            pending={pending}
            managed={managed}
            canReconnect={canReconnect}
            workspace={workspace}
            draft={draft}
            credentialInput={credentialInput}
            usesToken={usesToken}
            canKeepSavedToken={canKeepSavedToken}
            onChoosePreset={choosePreset}
            onChangeDisplayName={changeDisplayName}
            onChangeDraft={changeDestination}
            onChangeAuthKind={changeAuthKind}
            onChangeCredential={setCredentialInput}
          />

          <details ref={advanced} className="border-y border-border-subtle">
            <summary className="cursor-pointer py-md text-label font-medium leading-6 pointer-coarse:min-h-11">Advanced</summary>
            <div className="grid gap-sm pb-lg">
              {preset && (
                <DisplayNameField id={id} value={draft.display_name} onChange={changeDisplayName} />
              )}
              <Label htmlFor={id + "slug"}>Slug</Label>
              <Input
                id={id + "slug"}
                className="font-mono"
                required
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

function settings(server: McpServer | null): McpFormSettings {
  return {
    display_name: server?.display_name ?? "",
    endpoint_url: server?.endpoint_url ?? "",
    auth_kind: server?.auth_kind ?? "none",
    auth_header: server?.auth_header ?? null,
    enabled: server?.enabled ?? true,
  };
}
