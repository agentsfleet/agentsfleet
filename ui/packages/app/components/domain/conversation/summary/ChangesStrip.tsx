"use client";

import { use, useMemo } from "react";
import { Button } from "@agentsfleet/design-system";
import { RevealChangesContext } from "@/components/domain/shared/summary/FleetWorkSidebar";
import { CaretRightIcon, GitDiffIcon } from "@phosphor-icons/react/ssr";
import { useFleetDurableTaskView } from "../../tasks/FleetTaskProvider";
import type { RecordedChange } from "./recorded-changes";
import { recordedChanges, recordedChangeTotals } from "./recorded-changes";
import { RecordedChangeCounts } from "./RecordedChangeRows";

/** Only confirmed writes from this fleet's recorded turns enter the count. */
export function ChangesStrip() {
  const view = useFleetDurableTaskView();
  const subject = view?.subject;
  const turns = view?.turns;
  const repositories = view?.changeRepositories;
  const changes = useMemo(() => subject && turns ? recordedChanges(turns, {includeRunning: false, repositories}) : [], [subject, turns, repositories]);
  return <ChangedFilesFlap changes={changes} />;
}

/** The same presentation accepts a separately recorded repository-index receipt. */
export function ChangedFilesFlap({changes}: {changes: readonly RecordedChange[]}) {
  const reveal = use(RevealChangesContext);
  if (!changes.length) return null;
  const lines = recordedChangeTotals(changes);
  const style = "flex min-h-9 max-w-full items-center gap-sm rounded-md border border-border px-lg py-sm text-eyebrow text-muted-foreground";
  const label = <>
    <GitDiffIcon className="size-4 shrink-0" aria-hidden="true" />
    <span className="font-semibold">{changes.length} {changes.length === 1 ? "file changed" : "files changed"}</span>
    {lines.kind !== "unknown" ? <RecordedChangeCounts lines={lines} /> : null}
  </>;
  return <div data-changes-strip="" className="flex justify-center pb-md">
    {reveal ? <Button variant="ghost" size="compact" onClick={reveal} className={`${style} border font-normal hover:bg-muted hover:text-pulse focus-visible:outline-2 focus-visible:outline-ring pointer-coarse:min-h-11`}>
      {label}<CaretRightIcon className="size-4" aria-hidden="true" />
    </Button> : <div className={style}>{label}</div>}
  </div>;
}
