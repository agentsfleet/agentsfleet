"use client";

import type { ReactNode } from "react";
import { useId, useState } from "react";
import { Button, Section, cn } from "@agentsfleet/design-system";
import { CaretDownIcon } from "@phosphor-icons/react/ssr";

export type SummaryPreviewKind = keyof typeof LIST_LABEL;

// not a limit: the rest opens on a click
export const SUMMARY_PREVIEW_MAX_ROWS = 3;
const LIST_LABEL = {
  files: "Changed file paths",
  sources: "Web sources",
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
  if (!files && !canExpand) return children(false);
  const showAll = canExpand && expanded;
  return <>
    <Section id={listId} data-change-paths={files ? "" : undefined} aria-label={LIST_LABEL[kind]} tabIndex={showAll ? 0 : -1} className={cn("block", showAll &&
      "max-h-[min(55dvh,32rem)] overflow-y-auto overscroll-contain rounded-chip focus-visible:outline-2 focus-visible:outline-ring")}>
      {children(!showAll)}
    </Section>
    {canExpand && <Button variant="ghost" size="compact" className="min-h-9 gap-1 px-0 text-pulse hover:bg-transparent hover:text-pulse max-summary:min-h-11 pointer-coarse:min-h-11"
      aria-expanded={showAll} aria-controls={listId} onClick={() => setExpanded(value => !value)}>
      <CaretDownIcon aria-hidden="true" className={cn("size-4", showAll && "rotate-180")} />
      {showAll ? `Show fewer ${kind}` : `View all ${count} ${kind}`}
    </Button>}
  </>;
}
