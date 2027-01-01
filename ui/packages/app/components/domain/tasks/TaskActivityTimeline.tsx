"use client";

import { useState } from "react";
import { CopyButton, List, ListItem, OutputPanel } from "@agentsfleet/design-system";
import { CaretRightIcon, ClipboardTextIcon } from "@phosphor-icons/react/ssr";
import { readDurableTaskActivityHistory, durableTaskActivityLabel, type DurableTaskActivity } from "@/lib/task-activity";

/** Technical activity retains every recorded entry and the original copy output. */
export function DurableTaskActivityTimeline({value}: {value: unknown}) {
  const history = readDurableTaskActivityHistory(value);
  return history?.items.length ? <TaskActivityDetails items={history.items} /> : null;
}

export function TaskActivityDetails({items}: {items: DurableTaskActivity[]}) {
  const [open, setOpen] = useState(false);
  const rows = open ? items.map(item => ({item, lines: activityLines(item)})) : null;
  return <section className="min-w-0 border-t border-border-subtle" aria-label="Task activity">
    <details className="group/task-activity" onToggle={event => setOpen(event.currentTarget.open)}>
      <summary className="flex min-h-10 cursor-pointer list-none items-center gap-xs py-sm text-eyebrow text-muted-foreground marker:content-none [&::-webkit-details-marker]:hidden">
        <CaretRightIcon size={14} className="shrink-0 group-open/task-activity:rotate-90" aria-hidden="true" />
        Technical details ({items.length} {items.length === 1 ? "entry" : "entries"})
      </summary>
      {rows && <OutputPanel header={<><ClipboardTextIcon className="size-4 shrink-0" aria-hidden="true" /><span>Task activity</span>
        <CopyButton value={rows.flatMap(row => row.lines).join("\n")} label="Copy output" /></>}>
        <List variant="ordered" className="list-none space-y-0 p-lg font-mono text-label leading-[1.65] text-muted-foreground" aria-label="Durable task activity">
          {rows.map(({item, lines}) => <ListItem key={`${item.kind}:${item.progress.activity_id}:${item.progress.operation}:${item.progress.phase}`} className="break-words">
            {lines.map(line => <p key={line}>{line}</p>)}
          </ListItem>)}
        </List>
      </OutputPanel>}
    </details>
  </section>;
}

function activityLines(item: DurableTaskActivity): string[] {
  const {completed, total, bytes} = item.progress;
  const lines = [durableTaskActivityLabel(item)];
  if (total !== null) lines.push(`${completed} of ${total} objects`);
  if (bytes) lines.push(`${bytes.acknowledged} bytes acknowledged · ${bytes.missing} known missing bytes · ${bytes.reused} bytes reused`);
  return lines;
}
