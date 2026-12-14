import type { ChangeTotals, RecordedChange } from "./recorded-changes";
import { Fragment } from "react";
import { List, ListItem } from "@agentsfleet/design-system";
import { FileTextIcon } from "@phosphor-icons/react/ssr";

export function RecordedChangeRows({changes}: {changes: readonly RecordedChange[]}) {
  const allUnknown = changes.length > 0 && changes.every(change => change.lines.kind === "unknown");
  return <>
    {allUnknown ? <p className="py-xs text-eyebrow text-muted-foreground">Line totals unavailable</p> : null}
    <List variant="plain" aria-label="Changed files" className="space-y-0">
      {changes.map(change => <ListItem key={change.path} className="flex items-baseline gap-md border-border-subtle py-1 text-label leading-label not-first:border-t">
        <FileTextIcon size={16} className="mt-0.5 shrink-0 self-start text-muted-foreground" aria-hidden="true" />
        <span className="min-w-0 flex-1 font-mono"><span className="wrap-anywhere">{change.path.split("/").map((segment, index) =>
            <Fragment key={index}>{index > 0 && <>/<wbr /></>}{segment}</Fragment>)}</span>
          {change.running ? <span className="block font-sans text-eyebrow text-muted-foreground" data-chat-loading="true">Write in progress</span> : null}
        </span>
        {allUnknown ? null : <RecordedChangeCounts lines={change.lines} />}
      </ListItem>)}
    </List>
  </>;
}

/** Unknown is never rendered as zero, and incomplete receipts remain visibly partial. */
export function RecordedChangeCounts({lines}: {lines: ChangeTotals}) {
  if (lines.kind === "unknown") return <span className="font-sans text-eyebrow text-muted-foreground">Line totals unavailable</span>;
  return <span className="shrink-0 whitespace-nowrap text-eyebrow leading-eyebrow text-success">
    {lines.kind === "partial" ? <span className="font-sans text-muted-foreground">At least </span> : null}
    {lines.added > 0 || lines.removed === 0 ? <span className="text-success">+{lines.added}</span> : null}
    {lines.removed > 0 ? <>{lines.added > 0 && " "}<span className="font-medium text-destructive">−{lines.removed}</span></> : null}
  </span>;
}
