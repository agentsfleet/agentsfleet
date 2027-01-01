"use client";

import { useId, useRef, useState, type ReactNode } from "react";
import { Button, Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@agentsfleet/design-system";
import { SecretValueMask } from "@/components/domain/shared/secrets/SecretValueMask";
import type { Secret } from "@/lib/api/secrets";
import { restrictedFleetsOf, SECRET_KIND } from "@/lib/api/secrets-types";
import { providerLabel } from "@/lib/api/provider-label";

type Props = {secret: Secret; pending: boolean; protectedFromDelete: boolean; onEdit: (name: string) => void; onDelete: (name: string) => void};

export function secretType(secret: Secret): string {
  switch (secret.kind) {
    case SECRET_KIND.provider_key:
    case SECRET_KIND.custom_endpoint:
      return `${providerLabel(secret.provider)} key`;
    case SECRET_KIND.custom_secret:
      return "Secret";
    case SECRET_KIND.platform_key:
      return "Platform key";
    case SECRET_KIND.webhook_secret:
      return "Webhook secret";
    case SECRET_KIND.connection:
      return "Connected app";
    case SECRET_KIND.encryption_key:
      return "Encryption key";
    case SECRET_KIND.unplaceable:
      return "Unknown";
  }
}

export function SecretHostCell({secret}: {secret: Secret}) {
  if (secret.kind !== SECRET_KIND.custom_secret) {
    return <span className="text-text-dim">—</span>;
  }
  if (!secret.host) {
    return <span className="text-text-dim">Legacy (no host)</span>;
  }
  return <span className="wrap-anywhere font-mono text-mono font-normal leading-mono">{secret.host}</span>;
}

const ACCESS_UNAVAILABLE = "Access details unavailable";
const VISIBLE_FLEETS = 2;

/** Recorded fleet access: all fleets unless explicit restrictions opt specific fleets out. */
export function renderSecretAccess(secret: Secret) {
  if (secret.kind === SECRET_KIND.custom_secret && !secret.host) return <span className="text-text-dim">Needs destination host</span>;
  const restricted = restrictedFleetsOf(secret);
  if (restricted === null) return <span className="text-text-dim">{ACCESS_UNAVAILABLE}</span>;
  if (restricted.length === 0) return <span>All fleets</span>;
  const more = restricted.length - VISIBLE_FLEETS;
  return <span className="break-words text-text-dim">All except {restricted.slice(0, VISIBLE_FLEETS).map(fleet => fleet.name).join(", ")}{more > 0 ? ` +${more} more` : ""}</span>;
}

function accessSentence(secret: Secret): string {
  if (secret.kind === SECRET_KIND.custom_secret && !secret.host) {
    return "Legacy secret without a destination host. Replace it with a destination host to use it on fleets, or delete it.";
  }
  const restricted = restrictedFleetsOf(secret);
  if (restricted === null) return "Fleet access details are not available here.";
  if (restricted.length === 0) return "Available to all fleets in this workspace.";
  return `Restricted on ${restricted.map(fleet => fleet.name).join(", ")}. Available to all other fleets.`;
}

export function SecretActions({secret, pending, protectedFromDelete, onEdit, onDelete}: Props) {
  const dialogId = useId();
  const [dialog, setDialog] = useState<"idle" | "open" | "closing">("idle");
  const trigger = useRef<HTMLButtonElement>(null);
  const nextAction = useRef<(() => void) | null>(null);
  function handoff(action: (name: string) => void) {
    nextAction.current = () => action(secret.name);
    setDialog("closing");
  }
  // Keep the dialog through its exit animation so focus returns before the next dialog opens.
  return <>
    <Button ref={trigger} variant="ghost" size="compact" disabled={pending} aria-label={`Manage ${secret.name}`}
      aria-haspopup="dialog" aria-expanded={dialog === "open"} aria-controls={dialog === "open" ? dialogId : undefined}
      onClick={() => setDialog("open")}>Manage</Button>
    {dialog !== "idle" && <Dialog open={dialog === "open"} onOpenChange={open => setDialog(open ? "open" : "closing")}>
      <DialogContent id={dialogId} onCloseAutoFocus={event => {
        const next = nextAction.current;
        nextAction.current = null;
        event.preventDefault();
        if (!trigger.current?.isConnected) return;
        setDialog("idle");
        trigger.current.focus();
        next?.();
      }}>
        <DialogHeader><DialogTitle>Manage secret</DialogTitle><DialogDescription>
          <span className="mb-md block wrap-anywhere font-medium text-foreground">“{secret.name}”</span>
          {secret.kind === SECRET_KIND.custom_secret && secret.host && <span className="block wrap-anywhere">Sends to {secret.host}</span>} {accessSentence(secret)}
        </DialogDescription></DialogHeader>
        <p className="flex items-center gap-md text-label text-muted-foreground">
          {secretType(secret)} <SecretValueMask />
        </p>
        {protectedFromDelete ? <p className="text-eyebrow text-text-dim">This key is used by your active model. Choose another model before deleting it.</p> : null}
        <DialogFooter className="flex-wrap">
          <Button variant="outline" className="px-lg" disabled={pending} onClick={() => handoff(onEdit)}>Replace value</Button>
          <Button variant="outline" className="px-lg" disabled={pending || protectedFromDelete} onClick={() => handoff(onDelete)}>Delete secret</Button>
          <Button onClick={() => setDialog("closing")}>Done</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>}
  </>;
}

export function SecretNameCell({secret, access}: {secret: Secret; access: ReactNode}) {
  return <>
    <span className="wrap-anywhere font-mono text-mono font-normal leading-mono">{secret.name}</span>
    {secret.kind === SECRET_KIND.custom_secret && <span className="mt-xs block wrap-anywhere text-eyebrow font-normal leading-eyebrow text-muted-foreground @min-[40rem]/data-table:hidden">
      {secret.host ? <>Sends to {secret.host}<span className="block">{access}</span></> : "Legacy (no host) — replace or delete"}
    </span>}
  </>;
}
