import { OverflowLabel } from "@/components/shared/OverflowLabel";
import type { ChangeTotals, RecordedChange } from "./recorded-changes";
import { List, ListItem, cn } from "@agentsfleet/design-system";
import { FileTextIcon } from "@phosphor-icons/react/ssr";

/** A path and its recorded counts are the end of the Summary disclosure. */
export function RecordedChangeRows({changes, scrollable = false}: {changes: readonly RecordedChange[]; scrollable?: boolean}) {
  return <List variant="plain" aria-label={scrollable ? "Changed files" : undefined} tabIndex={scrollable ? 0 : undefined}
    className={cn("space-y-sm", scrollable && "max-h-64 overflow-y-auto rounded-chip focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring")}>
    {changes.map(change => <ListItem key={change.path} className="flex min-h-9 items-center gap-sm text-label">
      <FileTextIcon size={16} className="shrink-0 text-muted-foreground" aria-hidden="true" />
      <span className="min-w-0 flex-1 font-mono"><OverflowLabel title={change.path}>{change.path}</OverflowLabel>
        {change.running ? <span className="block font-sans text-eyebrow text-muted-foreground">Write in progress</span> : null}
      </span>
      <RecordedChangeCounts lines={change.lines} />
    </ListItem>)}
  </List>;
}

/** Unknown is never rendered as zero, and incomplete receipts remain visibly partial. */
export function RecordedChangeCounts({lines}: {lines: ChangeTotals}) {
  if (lines.kind === "unknown") return <span className="font-sans text-eyebrow text-muted-foreground">Line totals unavailable</span>;
  return <span className="inline-flex shrink-0 items-baseline gap-xs whitespace-nowrap font-mono text-eyebrow tabular-nums">
    {lines.kind === "partial" ? <span className="font-sans text-muted-foreground">At least</span> : null}
    {lines.added > 0 || lines.removed === 0 ? <span className="text-success">+{lines.added}</span> : null}
    {lines.removed > 0 ? <span className="text-destructive">−{lines.removed}</span> : null}
  </span>;
}
