"use client";

import { useEffect, useId, useRef, useState } from "react";
import { BookOpenIcon } from "@phosphor-icons/react/ssr";
import nextDynamic from "next/dynamic";
import { Alert, DropdownMenuGroup, DropdownMenuItem, DropdownMenuLabel, SwitchIndicator } from "@agentsfleet/design-system";
import type { MemoryAccess } from "@/lib/types";
import { setMemoryAccessAction } from "../../actions";
import { presentErrorString } from "@/lib/errors";

export const SavedMemoriesDialog = nextDynamic(() => import("./MemoryPanel").then(module => module.SavedMemoriesDialog), {ssr: false});

const GRANTS = [
  {grant: "read", label: "Read shared memories", description: "Use memories from other fleets."},
  {grant: "publish", label: "Share memories", description: "Let other fleets use what it shares."},
] as const;

export function MemoryMenu({sharing, onBrowse}: {sharing: ReturnType<typeof useMemorySharing>; onBrowse: () => void}) {
  const descriptionId = useId();
  const {access, notice, saving, flip} = sharing;
  return <DropdownMenuGroup>
    {access ? <>
      <DropdownMenuLabel variant="name" className="text-eyebrow">Workspace memory</DropdownMenuLabel>
      {GRANTS.map(({grant, label, description}) => <DropdownMenuItem key={grant} role="menuitemcheckbox"
        aria-label={label} aria-describedby={`${descriptionId}-${grant}`} aria-checked={access[grant]} disabled={saving}
        className="justify-between gap-sm" onSelect={event => {event.preventDefault(); void flip(grant);}}>
        <span className="min-w-0 flex-1"><span className="block font-semibold">{label}</span>
          <span id={`${descriptionId}-${grant}`} className="block text-eyebrow leading-eyebrow text-muted-foreground">{description}</span></span>
        <SwitchIndicator checked={access[grant]} />
      </DropdownMenuItem>)}
      {notice ? <Alert variant="destructive">{notice}</Alert> : null}
    </> : null}
    <DropdownMenuItem onSelect={onBrowse}>
      <BookOpenIcon aria-hidden="true" />Saved memories
    </DropdownMenuItem>
  </DropdownMenuGroup>;
}

export function useMemorySharing(workspaceId: string, fleetId: string, initial: MemoryAccess | undefined) {
  const [access, setAccess] = useState(initial);
  const [notice, setNotice] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const inFlight = useRef(false);
  useEffect(() => {if (!inFlight.current) setAccess(initial);}, [initial]);
  const flip = async (grant: keyof MemoryAccess): Promise<void> => {
    if (!access || inFlight.current) return;
    inFlight.current = true; setSaving(true); setNotice(null);
    try {
      const result = await setMemoryAccessAction(workspaceId, fleetId, {[grant]: !access[grant]});
      if (result.ok) setAccess(result.data);
      else setNotice(presentErrorString({message: result.error, errorCode: result.errorCode, action: "change memory sharing"}));
    } catch {setNotice("Memory sharing could not be changed. Try again.");}
    finally {inFlight.current = false; setSaving(false);}
  };
  return {access: initial ? access : undefined, notice, saving, flip};
}
