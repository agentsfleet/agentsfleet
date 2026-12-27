"use client";

import type { MemoryAccess } from "@/lib/types";
import { useEffect, useId, useRef, useState } from "react";
import { Alert, Button, Label, Switch } from "@agentsfleet/design-system";
import { EVENTS, type EventProps } from "@/lib/analytics/events";
import { captureProductEvent } from "@/lib/analytics/posthog";
import { isDefiniteRefusal } from "@/lib/api/errors";
import { readFleetDetail } from "@/lib/api/fleet-client";
import { presentErrorString } from "@/lib/errors";
import { setMemoryAccessAction } from "@/app/(dashboard)/w/[workspaceId]/fleets/actions";

export function warnMemoryRequest(operation: EventProps[typeof EVENTS.fleet_memory_request_failed]["operation"]) {
  captureProductEvent(EVENTS.fleet_memory_request_failed, {level: "warn", operation});
}

export type Sharing = ReturnType<typeof useMemorySharing>;

export function MemorySharing({sharing}: {sharing: Sharing}) {
  const id = useId();
  const {access, notice, saving, change} = sharing;
  if (!sharing.editable) return null;
  if (!access) return <Alert variant="warning" className="mb-xl">
    We couldn’t confirm memory sharing.
    <Button variant="link" disabled={saving} onClick={() => {void change();}}>Check again</Button>
  </Alert>;
  return <div className="mb-xl space-y-md">
    <div className="flex items-center justify-between gap-lg rounded-control border border-border-subtle bg-background px-lg py-md">
      <div className="min-w-0 space-y-xs">
        <Label htmlFor={id} className="block cursor-pointer text-body-sm font-semibold">Share memories</Label>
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
  const latest = useRef(initial);
  const owner = useRef(new AbortController());
  useEffect(() => {
    const controller = new AbortController();
    owner.current = controller;
    return () => controller.abort();
  }, [workspaceId, fleetId]);
  useEffect(() => {
    latest.current = initial;
    if (!inFlight.current) setAccess(initial);
  }, [initial]);
  const change = async (enabled?: boolean): Promise<void> => {
    if (inFlight.current) return;
    const {signal} = owner.current;
    inFlight.current = true; setSaving(true); setNotice(null);
    try {
      if (enabled !== undefined) {
        const result = await setMemoryAccessAction(workspaceId, fleetId, {read: enabled, publish: enabled}).catch(() => {
          warnMemoryRequest("save");
          return null;
        });
        if (result?.ok) {setAccess(result.data); return;}
        if (result && isDefiniteRefusal(result.status)) {
          if (latest.current !== initial) setAccess(latest.current);
          setNotice(presentErrorString({message: result.error, errorCode: result.errorCode, action: "change memory sharing"}));
          return;
        }
      }
      // A dropped reply can still mean the write succeeded. Check without repeating the write.
      const detail = await readFleetDetail(workspaceId, fleetId, signal);
      setAccess(detail.memory_access);
      if (enabled !== undefined && (detail.memory_access.read !== enabled || detail.memory_access.publish !== enabled)) {
        setNotice("Memory sharing didn’t change. Try again.");
      }
    } catch {
      if (!signal.aborted) warnMemoryRequest("confirm");
      setAccess(undefined);
    }
    finally {inFlight.current = false; setSaving(false);}
  };
  return {access: initial ? access : undefined, editable: !!initial, notice, saving, change};
}

function describeSharing({read, publish}: MemoryAccess) {
  // Keep existing one-way grants intact until the user chooses to stop sharing.
  if (read !== publish) return read
    ? "This fleet only receives memories from other fleets."
    : "This fleet only sends memories to other fleets.";
  return "Share and receive memories with other fleets in this workspace.";
}
