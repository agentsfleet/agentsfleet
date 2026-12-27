"use client";

import { useEffect, useRef, useState } from "react";
import {
  Alert, Badge, formatTimeAbsolute,
  Button,
  ConfirmDialog,
  Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle, Spinner,
  EmptyState,
  List,
  ListItem,
  Section,
  Time,
} from "@agentsfleet/design-system";
import { FileTextIcon, TrashIcon } from "@phosphor-icons/react/ssr";
import { useFleetLists } from "@/components/domain/fleet/FleetListsProvider";
import { byInstant } from "@/lib/api/decode";
import type { MemoryEntry } from "@/lib/types";
import { forgetMemoryAction, listFleetMemoriesAction } from "@/app/(dashboard)/w/[workspaceId]/fleets/actions";
import { directVoidOrAction } from "@/lib/auth/browser-api";
import { captureProductEvent } from "@/lib/analytics/posthog";
import { EVENTS } from "@/lib/analytics/events";
import { presentErrorString } from "@/lib/errors";
import { MemorySharing, type Sharing, warnMemoryRequest } from "./MemorySharing";
import {
  MEMORY_EMPTY_DESCRIPTION,
  MEMORY_EMPTY_TITLE,
  MEMORY_FORGET_CONFIRM_LABEL,
  MEMORY_FORGET_DIALOG_TITLE,
  MEMORY_FORGET_LABEL,
  MEMORY_FORGET_MISSING,
  OUTCOME,
} from "./console-copy";

// HTTP 404 — the key was already gone (UZ-MEM-004). The panel surfaces this and
// leaves its list unchanged rather than treating it as a hard failure (§5).
const NOT_FOUND = 404;

const VISIBILITY_WORKSPACE = "workspace";

function writtenBy(entry: MemoryEntry, fleetId: string): boolean {
  return entry.writer_fleet_id === fleetId;
}

type Props = {
  workspaceId: string;
  fleetId: string;
  entries: MemoryEntry[];
  canForget?: boolean;
  hasMore?: boolean;
};

export default function MemoryPanel({ workspaceId, fleetId, entries: initial, canForget = true, hasMore = false }: Props) {
  const hiddenVersions = useRef(new Map<string, string>());
  const [entries, setEntries] = useState(initial);
  const [pendingEntry, setPendingEntry] = useState<MemoryEntry | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const reloadLists = useFleetLists()?.reload;

  useEffect(() => {
    for (const [key, hiddenAt] of hiddenVersions.current) {
      const current = initial.find((entry) => entry.key === key && writtenBy(entry, fleetId));
      if (!current || byInstant(current.updated_at, hiddenAt) > 0) hiddenVersions.current.delete(key);
    }
    setEntries(initial.filter((entry) => !(writtenBy(entry, fleetId) && hiddenVersions.current.has(entry.key))));
  }, [initial, fleetId]);

  async function forget(entry: MemoryEntry) {
    const key = entry.key;
    setNotice(null);
    const result = await forgetMemoryDirectOrAction(workspaceId, fleetId, key);
    setPendingEntry(null);
    if (result.ok) {
      hiddenVersions.current.set(key, entry.updated_at);
      setEntries((prev) => prev.filter((e) => e.key !== key || !writtenBy(e, fleetId)));
      reloadLists?.();
      captureProductEvent(EVENTS.fleet_memory_forgotten, { fleet_id: fleetId, outcome: OUTCOME.success });
      return;
    }
    captureProductEvent(EVENTS.fleet_memory_forgotten, { fleet_id: fleetId, outcome: OUTCOME.failure });
    // A missing key is not a hard error — the entry is already gone, so say so
    // and leave the list as-is (§5, Failure Modes).
    if (result.status === NOT_FOUND) {
      setNotice(MEMORY_FORGET_MISSING);
      return;
    }
    setNotice(presentErrorString({ errorCode: result.errorCode, message: result.error, action: "forget this memory" }));
  }

  return (
    <Section className="gap-xl">
      {notice ? <Alert variant="warning">{notice}</Alert> : null}
      {entries.length === 0 && !hasMore ? <EmptyState icon={<FileTextIcon size={20} />} title={MEMORY_EMPTY_TITLE} description={MEMORY_EMPTY_DESCRIPTION}
        className="border-0 bg-background" /> : <>
        <MemoryGroup title="Saved by this fleet" entries={entries.filter(entry => writtenBy(entry, fleetId))} own forget={canForget ? setPendingEntry : undefined} />
        <MemoryGroup title="Shared by other fleets" entries={entries.filter(entry => !writtenBy(entry, fleetId))} />
      </>}
      <ConfirmDialog
        open={pendingEntry !== null}
        onOpenChange={() => setPendingEntry(null)}
        intent="destructive"
        title={MEMORY_FORGET_DIALOG_TITLE}
        description={pendingEntry ? <>
          <span>{pendingEntry.visibility === VISIBILITY_WORKSPACE ? "Fleets in this workspace will lose access to this memory." : "This fleet will stop using this memory."}</span>
          <span className="mt-lg block wrap-anywhere rounded-control bg-background p-lg text-foreground">{pendingEntry.content}</span>
        </> : undefined}
        confirmLabel={MEMORY_FORGET_CONFIRM_LABEL}
        onConfirm={pendingEntry ? () => forget(pendingEntry) : undefined}
      />
    </Section>
  );
}

function MemoryGroup({title, entries, own, forget}: {title: string; own?: boolean; entries: MemoryEntry[]; forget?: (entry: MemoryEntry) => void}) {
  if (!entries.length) return null;
  return <Section aria-label={title} className="gap-sm">
    <h3 className="text-body-sm font-semibold text-muted-foreground">{title}</h3>
    <List variant="plain" className="space-y-0 divide-y divide-border-subtle rounded-control border border-border-subtle bg-background">
      {entries.map(entry => <ListItem key={`${entry.writer_fleet_id}:${entry.key}`}
        className="flex items-center gap-sm px-lg py-md">
        <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-md gap-y-sm">
          <p className="min-w-0 flex-auto wrap-anywhere text-body-sm leading-body-sm text-foreground">{entry.content}</p>
          <span className="inline-flex items-center gap-md whitespace-nowrap text-eyebrow leading-eyebrow text-muted-foreground">
            {own ? <Badge className="px-sm py-0">{entry.visibility === VISIBILITY_WORKSPACE ? "Shared" : "Private"}</Badge> : null}
            <MemoryTime value={entry.updated_at} />
          </span>
        </div>
        {forget ? <Button variant="ghost" size="icon-header" onClick={() => forget(entry)} aria-label={`${MEMORY_FORGET_LABEL} ${entry.key}`}
          title={MEMORY_FORGET_LABEL} className="shrink-0 text-muted-foreground hover:text-destructive"><TrashIcon aria-hidden="true" /></Button> : null}
      </ListItem>)}
    </List>
  </Section>;
}

function MemoryTime({value}: {value: string}) {
  const updated = `Updated ${formatTimeAbsolute(value)}`;
  return <Time value={value} format="date" tooltipContent={updated} aria-label={updated} />;
}

function forgetMemoryDirectOrAction(workspaceId: string, fleetId: string, key: string) {
  return directVoidOrAction(
    `/v1/workspaces/${encodeURIComponent(workspaceId)}/fleets/${encodeURIComponent(fleetId)}/memories/${encodeURIComponent(key)}`,
    { method: "DELETE" },
    () => forgetMemoryAction(workspaceId, fleetId, key),
  );
}

type MemoryState = {
  entries: MemoryEntry[];
  cursor: string | null;
} & ({status: "loading" | "ready"} | {status: "error"; message: string});

function MemoryBrowser({workspaceId, fleetId, canForget}: {workspaceId: string; fleetId: string; canForget: boolean}) {
  const [state, setState] = useState<MemoryState>({entries: [], cursor: null, status: "loading"});
  const seen = useRef(new Set<string>());
  const {entries, cursor, status} = state;
  useEffect(() => {
    if (status !== "loading") return;
    let current = true;
    function fail(message: string, clear = false) {
      if (!current) return;
      if (clear) seen.current.clear();
      setState(prev => ({...prev, ...(clear ? {entries: [], cursor: null} : {}), status: "error", message}));
    }
    void listFleetMemoriesAction(workspaceId, fleetId, cursor).then(result => {
      if (!current) return;
      if (!result.ok) {
        fail(presentErrorString({message: result.error, errorCode: result.errorCode, action: "load saved memories"}),
          result.status === 401 || result.status === 403 || result.status === 404);
        return;
      }
      const {items, next_cursor: next} = result.data;
      if (next && seen.current.has(next)) {
        fail("Couldn’t load more memories. Try again.");
        return;
      }
      if (next) seen.current.add(next);
      setState(prev => ({status: "ready", entries: [...prev.entries, ...items], cursor: next}));
    }).catch(() => {
      if (current) warnMemoryRequest("list");
      fail("Saved memories could not be loaded.");
    });
    return () => {current = false;};
  }, [workspaceId, fleetId, cursor, status]);
  const load = () => setState({entries, cursor, status: "loading"});
  if (status === "loading" && !entries.length) return <MemorySpinner />;
  return <>
    {entries.length || status === "ready" ? <MemoryPanel workspaceId={workspaceId} fleetId={fleetId} entries={entries} canForget={canForget} hasMore={!!cursor} /> : null}
    {status === "error" ? <Alert variant="destructive">
      {state.message}<Button variant="link" onClick={load}>Try again</Button>
    </Alert> : cursor ? <Button variant="ghost" className="mt-md w-full" disabled={status === "loading"} onClick={load}>
      {status === "loading" ? <Spinner size="sm" label="Loading more memories" /> : "Show more memories"}
    </Button> : null}
  </>;
}

export function SavedMemoriesDialog({workspaceId, fleetId, sharing, reading, onClose, restoreFocus}: {
  sharing: Sharing; reading: boolean;
  workspaceId: string; fleetId: string; onClose: () => void; restoreFocus: () => void;
}) {
  return <Dialog open onOpenChange={onClose}>
    <DialogContent className="ph-no-capture ph-no-record flex max-w-xl flex-col overflow-hidden p-0"
      onCloseAutoFocus={event => {event.preventDefault(); restoreFocus();}}>
      <DialogHeader className="shrink-0 px-lg py-xl pr-16 sm:px-2xl sm:pr-16">
        <DialogTitle>Saved memories</DialogTitle>
        <DialogDescription className="sr-only">What this fleet remembers.</DialogDescription>
      </DialogHeader>
      <div className="min-h-0 overflow-y-auto px-lg pb-2xl sm:px-2xl">
        <MemorySharing sharing={sharing} />
        <div className="h-[min(17rem,50dvh)]">
          <MemoryBrowser key={`${workspaceId}/${fleetId}/${sharing.access?.read ?? reading}`} workspaceId={workspaceId} fleetId={fleetId} canForget={sharing.editable} />
        </div>
      </div>
    </DialogContent>
  </Dialog>;
}

function MemorySpinner() {
  return <div className="grid h-full place-items-center rounded-control bg-background">
    <Spinner size="sm" label="Loading saved memories" />
  </div>;
}
