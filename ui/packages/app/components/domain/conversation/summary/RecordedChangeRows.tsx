import type { ChangeTotals, RecordedChange } from "./recorded-changes";
import { List, ListItem, cn } from "@agentsfleet/design-system";
import { FileTextIcon } from "@phosphor-icons/react/ssr";

export function RecordedChangeRows({changes, phoneLimit}: {changes: readonly RecordedChange[]; phoneLimit?: number}) {
  return <List variant="plain" aria-label="Changed files" className="divide-y divide-border-subtle">
    {changes.map((change, index) => <ListItem key={change.path} className={cn("flex items-baseline gap-2 py-1 text-label",
      phoneLimit !== undefined && index >= phoneLimit && "hidden summary:flex")}>
      <FileTextIcon size={16} className="mt-0.5 shrink-0 self-start text-muted-foreground" aria-hidden="true" />
      <span className="min-w-0 flex-1 font-mono"><span className="wrap-anywhere">{change.path}</span>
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
