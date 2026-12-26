import type { ChangeTotals, RecordedChange } from "./recorded-changes";
import { Fragment, use, useState } from "react";
import { OverflowLabel } from "@/components/shared/OverflowLabel";
import { CurrentWorkSummaryContext } from "@/components/domain/shared/summary/FleetWorkSidebar";
import { Button, List, ListItem } from "@agentsfleet/design-system";

export function RecordedChangeRows({changes, preview}: {changes: readonly RecordedChange[]; preview?: boolean}) {
  const compact = use(CurrentWorkSummaryContext) && preview;
  const allUnknown = changes.length > 0 && changes.every(change => change.lines.kind === "unknown");
  return <>
    {allUnknown ? <p className="py-xs pl-6 text-eyebrow text-muted-foreground">Line totals unavailable</p> : null}
    <List variant="plain" aria-label="Changed files" className="space-y-0">
      {changes.map(change => <ListItem key={change.path} className="flex items-baseline gap-md py-1 pl-6 text-label leading-label">
        {compact && !change.running ? <PreviewPath path={change.path} /> : <span className="min-w-0 flex-1 font-mono text-eyebrow font-semibold leading-label"><span className="wrap-anywhere">{change.path.split("/").map((segment, index) =>
            <Fragment key={index}>{index > 0 && <>/<wbr /></>}{segment}</Fragment>)}</span>
          {change.running ? <span className="block font-sans text-eyebrow text-muted-foreground" data-chat-loading="true">Write in progress</span> : null}
        </span>}
        {allUnknown ? null : <RecordedChangeCounts lines={change.lines} />}
      </ListItem>)}
    </List>
  </>;
}

/** Unknown is never rendered as zero, and incomplete receipts remain visibly partial. */
export function RecordedChangeCounts({lines}: {lines: ChangeTotals}) {
  if (lines.kind === "unknown") return <span className="font-sans text-eyebrow text-muted-foreground">Line totals unavailable</span>;
  return <span className="shrink-0 whitespace-nowrap text-eyebrow font-normal leading-eyebrow text-success">
    {lines.kind === "partial" ? <span className="font-sans text-muted-foreground">At least </span> : null}
    {lines.added > 0 || lines.removed === 0 ? <span className="text-success">+{lines.added}</span> : null}
    {lines.removed > 0 ? <>{lines.added > 0 && " "}<span className="text-destructive">−{lines.removed}</span></> : null}
  </span>;
}

/** The preview uses interactive paths. The full list wraps
 * normally so a large change set stays one keyboard stop. */
function PreviewPath({path}: {path: string}) {
  const [expanded, setExpanded] = useState(false);
  if (!path.includes("/")) return <OverflowLabel title={path} className="summary-name flex-1 font-mono text-eyebrow font-semibold leading-label">{path}</OverflowLabel>;
  return <Button variant="ghost" size="compact" wrap className="change-path motion-reduce:transition-none block min-w-0 flex-1 px-0 text-inherit rounded-sm text-left font-mono wrap-anywhere focus-visible:outline-2 focus-visible:outline-ring"
    title={path} aria-expanded={expanded} onClick={() => setExpanded(value => !value)}>
    <span>{path}</span>
  </Button>;
}
