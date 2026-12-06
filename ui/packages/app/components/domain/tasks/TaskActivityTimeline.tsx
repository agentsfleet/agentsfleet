"use client";

import { useState } from "react";
import { List, ListItem, OutputPanel } from "@agentsfleet/design-system";
import { ClipboardTextIcon } from "@phosphor-icons/react/ssr";
import { InlineOutputToggle } from "@/components/domain/shared/chat/InlineOutputToggle";
import { latestDurableTaskActivity, readDurableTaskActivityHistory, durableTaskActivityLabel } from "@/lib/task-activity";

const PREVIEW_COUNT = 3;

/** Public progress stays separate from private model reasoning and native task status. */
export function DurableTaskActivityTimeline({value, running}: {value: unknown; running: boolean}) {
  const [expanded, setExpanded] = useState(false);
  const history = readDurableTaskActivityHistory(value);
  if (!history) return null;
  const latest = latestDurableTaskActivity(history).at(-1);
  if (!latest) return null;
  const pending = ["starting", "preparing", "scanning", "uploading", "verifying", "restoring"].includes(latest.progress.phase);
  const items = expanded ? history.items : history.items.slice(0, PREVIEW_COUNT);
  const latestLabel = durableTaskActivityLabel(latest);
  const footer = pending && !running ? `${latestLabel} · no confirmed completion recorded` : history.items.length > 1 ? latestLabel : null;
  return <section className="my-sm space-y-xs" aria-label="Task activity">
    <OutputPanel header={<><ClipboardTextIcon className="size-4 shrink-0" aria-hidden="true" />Task activity</>} footer={footer}>
    <List variant="ordered" className="flex list-none flex-col gap-1 px-lg py-md text-label text-foreground" aria-label="Durable task activity">
      {items.map(item => <ListItem key={`${item.kind}:${item.progress.activity_id}:${item.progress.operation}:${item.progress.phase}`} className="break-words">
        <p>{durableTaskActivityLabel(item)}</p>
        {item.progress.total === null ? null : <p className="text-eyebrow">{item.progress.completed} of {item.progress.total} objects</p>}
        {item.progress.bytes ? <p className="text-eyebrow">
          {item.progress.bytes.acknowledged} bytes acknowledged · {item.progress.bytes.missing} known missing bytes · {item.progress.bytes.reused} bytes reused
        </p> : null}
      </ListItem>)}
    </List>
    </OutputPanel>
    {history.items.length > PREVIEW_COUNT ? <InlineOutputToggle expanded={expanded} onToggle={() => setExpanded(value => !value)} /> : null}
  </section>;
}
