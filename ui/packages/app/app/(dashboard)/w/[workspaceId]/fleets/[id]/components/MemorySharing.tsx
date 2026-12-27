"use client";

import { useEffect, useId, useRef, useState } from "react";
import { Alert, Switch } from "@agentsfleet/design-system";
import type { MemoryAccess } from "@/lib/types";
import { presentErrorString } from "@/lib/errors";
import { setMemoryAccessAction } from "../../actions";

export type Sharing = ReturnType<typeof useMemorySharing>;

function describeSharing({read, publish}: MemoryAccess) {
  // Keep existing one-way grants intact until the user chooses to stop sharing.
  if (read !== publish) return read
    ? "This fleet only receives memories from other fleets."
    : "This fleet only sends memories to other fleets.";
  return "Share and receive memories with other fleets in this workspace.";
}

export function MemorySharing({sharing}: {sharing: Sharing}) {
  const id = useId();
  const {access, notice, saving, change} = sharing;
  if (!access) return null;
  return <div className="mb-xl space-y-md">
    <div className="flex items-center justify-between gap-lg rounded-control border border-border-subtle bg-background px-lg py-md">
      <div className="min-w-0 space-y-xs">
        <label htmlFor={id} className="block cursor-pointer text-body-sm font-semibold">Share memories</label>
        <p id={`${id}-help`} className="text-eyebrow leading-eyebrow text-muted-foreground">{describeSharing(access)}</p>
      </div>
      <Switch id={id} aria-describedby={`${id}-help`} checked={access.read || access.publish}
        aria-disabled={saving} aria-busy={saving} onCheckedChange={enabled => {void change(enabled);}} />
    </div>
    {notice ? <Alert variant="destructive">{notice}</Alert> : null}
  </div>;
}

export function useMemorySharing(workspaceId: string, fleetId: string, initial: MemoryAccess | undefined) {
  const [access, setAccess] = useState(initial);
  const [notice, setNotice] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const inFlight = useRef(false);
  useEffect(() => {if (!inFlight.current) setAccess(initial);}, [initial]);
  const change = async (enabled: boolean): Promise<void> => {
    if (!access || inFlight.current) return;
    inFlight.current = true; setSaving(true); setNotice(null);
    try {
      const result = await setMemoryAccessAction(workspaceId, fleetId, {read: enabled, publish: enabled});
      if (result.ok) setAccess(result.data);
      else setNotice(presentErrorString({message: result.error, errorCode: result.errorCode, action: "change memory sharing"}));
    } catch {setNotice("Memory sharing could not be changed. Try again.");}
    finally {inFlight.current = false; setSaving(false);}
  };
  return {access: initial ? access : undefined, notice, saving, change};
}
