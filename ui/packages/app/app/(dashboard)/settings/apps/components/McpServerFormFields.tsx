"use client";

import { Input, Label } from "@agentsfleet/design-system";
import type { McpAuthKind, McpServer } from "@/lib/api/mcp-servers";
import type { McpFormSettings, Preset } from "../mcp-presets";
import { HostedSignIn } from "./HostedMcpConnection";

const AUTH_KINDS: readonly McpAuthKind[] = ["none", "bearer_secret", "header_secret"];
const SELECT_STYLE =
  "min-h-11 w-full rounded-control border border-border bg-background px-lg py-sm text-label text-foreground max-summary:text-base focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring";

type FieldsProps = {
  id: string;
  base: McpServer | null;
  preset: Preset | undefined;
  presets: Preset[];
  pending: boolean;
  managed: boolean;
  canReconnect: boolean;
  workspace?: string;
  draft: McpFormSettings;
  credentialInput: string;
  usesToken: boolean;
  canKeepSavedToken: boolean;
  onChoosePreset: (name: string) => void;
  onChangeDisplayName: (value: string) => void;
  onChangeDraft: (next: McpFormSettings) => void;
  onChangeAuthKind: (next: McpAuthKind) => void;
  onChangeCredential: (value: string) => void;
};

/** Authentication, endpoint, preset, and inline write-only token fields for McpServerEditor. */
export function McpServerFormFields({
  id,
  base,
  preset,
  presets,
  pending,
  managed,
  canReconnect,
  workspace,
  draft,
  credentialInput,
  usesToken,
  canKeepSavedToken,
  onChoosePreset,
  onChangeDisplayName,
  onChangeDraft,
  onChangeAuthKind,
  onChangeCredential,
}: FieldsProps) {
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
    <>
      {!base && presets.length > 0 && (
        <div className="grid gap-sm">
          <Label htmlFor={id + "preset"}>Quick setup</Label>
          <select
            id={id + "preset"}
            className={SELECT_STYLE}
            disabled={pending}
            value={preset?.name ?? ""}
            onChange={e => onChoosePreset(e.target.value)}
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
      ) : (
        <DisplayNameField id={id} value={draft.display_name} onChange={onChangeDisplayName} />
      )}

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
            onChange={e => onChangeDraft({...draft, endpoint_url: e.target.value})}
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
            className={SELECT_STYLE}
            id={id + "auth"}
            value={draft.auth_kind}
            onChange={e => {
              if (isMcpAuthKind(e.target.value)) onChangeAuthKind(e.target.value);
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
            onChange={e => onChangeDraft({...draft, auth_header: e.target.value})}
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
            onChange={e => onChangeCredential(e.target.value)}
          />
          <p id={id + "credential-hint"} className="text-eyebrow leading-eyebrow text-text-dim">{tokenHint}</p>
        </div>
      )}
    </>
  );
}

export function DisplayNameField({
  id,
  value,
  onChange,
}: {
  id: string;
  value: string;
  onChange: (next: string) => void;
}) {
  return (
    <div className="grid gap-sm">
      <Label htmlFor={id + "name"}>Display name</Label>
      <Input
        id={id + "name"}
        required
        maxLength={128}
        value={value}
        onChange={e => onChange(e.target.value)}
      />
    </div>
  );
}

function isMcpAuthKind(value: string): value is McpAuthKind {
  return AUTH_KINDS.some(kind => kind === value);
}
