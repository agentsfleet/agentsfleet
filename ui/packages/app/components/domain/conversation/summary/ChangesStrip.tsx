"use client";

import { useMemo } from "react";
import { GitDiffIcon } from "@phosphor-icons/react/ssr";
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
  if (!changes.length) return null;
  const lines = recordedChangeTotals(changes);
  return <div data-changes-strip="" className="flex justify-center pb-md">
    <div className="flex min-h-9 max-w-full items-center gap-sm rounded-md border border-border bg-muted px-lg py-sm text-eyebrow text-muted-foreground">
      <GitDiffIcon className="size-4 shrink-0" aria-hidden="true" />
      <span className="font-medium">{changes.length} {changes.length === 1 ? "file changed" : "files changed"}</span>
      {lines.kind !== "unknown" ? <RecordedChangeCounts lines={lines} /> : null}
    </div>
  </div>;
}
