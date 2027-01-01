"use client";

import type { ReactNode } from "react";
import { useId, useState } from "react";
import { Button, Section, cn } from "@agentsfleet/design-system";
import { CaretDownIcon } from "@phosphor-icons/react/ssr";

export type SummaryPreviewKind = keyof typeof LIST_LABEL;

export const SUMMARY_PREVIEW_MAX_ROWS = 3;
const LIST_LABEL = {
  tasks: "Saved tasks",
  subagents: "Recorded subagents",
  "pull requests": "Related pull requests",
  outputs: "Published outputs",
  "wake-ups": "Schedule and trigger list",
  memories: "Pinned memories",
  attachments: "Attached file names",
  "policy repositories": "Policy repositories",
  files: "Changed file paths",
  sources: "Web sources",
  repositories: "Checkout repositories",
  "access entries": "Access entries",
  "background processes": "Recorded processes",
};

export function SummaryPreview({kind, count, children}: {
  kind: SummaryPreviewKind; count: number; children: (preview: boolean) => ReactNode;
}) {
  const listId = useId();
  const [expanded, setExpanded] = useState(false);
  const files = kind === "files";
  const canExpand = count > SUMMARY_PREVIEW_MAX_ROWS;
  // Task rows own drafts. Changing their wrapper as work arrives would remount the editors.
  if (!files && kind !== "tasks" && !canExpand) return children(false);
  const showAll = canExpand && expanded;
  return <>
    <Section id={listId} data-change-paths={files ? "" : undefined} aria-label={LIST_LABEL[kind]} tabIndex={showAll ? 0 : -1} className={cn("block", showAll &&
      "max-h-[min(55dvh,32rem)] overflow-y-auto overscroll-contain rounded-chip focus-visible:outline-2 focus-visible:outline-ring")}>
      {children(!showAll)}
    </Section>
    {canExpand && <Button variant="ghost" size="compact" className="min-h-9 gap-md px-0 text-pulse hover:bg-transparent hover:text-pulse max-summary:min-h-11 pointer-coarse:min-h-11"
      aria-expanded={showAll} aria-controls={listId} onClick={() => setExpanded(value => !value)}>
      <CaretDownIcon aria-hidden="true" className={cn("size-4 shrink-0", showAll && "rotate-180")} />
      {showAll ? `Show fewer ${kind}` : `View all ${count} ${kind}`}
    </Button>}
  </>;
}

/** Slice before constructing row elements, so collapsed lists only mount three rows. */
export function SummaryItems<T>({kind, items, keepVisible, children}: {
  kind: SummaryPreviewKind; items: readonly T[]; keepVisible?: T; children: (visible: readonly T[]) => ReactNode;
}) {
  return <SummaryPreview kind={kind} count={items.length}>
    {preview => {
      if (!preview) return children(items);
      const visible = items.slice(0, SUMMARY_PREVIEW_MAX_ROWS);
      if (keepVisible !== undefined && !visible.includes(keepVisible)) visible[visible.length - 1] = keepVisible;
      return children(visible);
    }}
  </SummaryPreview>;
}
