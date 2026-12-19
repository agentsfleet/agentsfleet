"use client";

import { useState } from "react";
import { CopyButton, List, ListItem, OutputPanel } from "@agentsfleet/design-system";
import { ClipboardTextIcon } from "@phosphor-icons/react/ssr";
import { InlineOutputToggle } from "@/components/domain/shared/chat/InlineOutputToggle";
import { latestDurableTaskActivity, readDurableTaskActivityHistory, durableTaskActivityLabel, type DurableTaskActivity } from "@/lib/task-activity";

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
  return <section className="my-lg space-y-xs" aria-label="Task activity">
    <OutputPanel header={<><ClipboardTextIcon className="size-4 shrink-0" aria-hidden="true" /><span data-chat-loading={running && pending}>Task activity</span>
      <CopyButton value={history.items.flatMap(activityLines).join("\n")} label="Copy output" /></>} footer={footer}>
    <List variant="ordered" className="list-none space-y-0 p-lg font-mono text-label leading-[1.65] text-muted-foreground" aria-label="Durable task activity">
      {items.map(item => <ListItem key={`${item.kind}:${item.progress.activity_id}:${item.progress.operation}:${item.progress.phase}`} className="break-words">
        {activityLines(item).map(line => <p key={line}>{line}</p>)}
      </ListItem>)}
    </List>
    </OutputPanel>
    {history.items.length > PREVIEW_COUNT ? <div className="flex items-center gap-md">
      {!expanded && <span className="shrink-0 text-eyebrow text-text-dim">{history.items.length - PREVIEW_COUNT} more {history.items.length - PREVIEW_COUNT === 1 ? "entry" : "entries"}</span>}
      <InlineOutputToggle expanded={expanded} onToggle={() => setExpanded(value => !value)} />
    </div> : null}
  </section>;
}

function activityLines(item: DurableTaskActivity): string[] {
  const {completed, total, bytes} = item.progress;
  const lines = [durableTaskActivityLabel(item)];
  if (total !== null) lines.push(`${completed} of ${total} objects`);
  if (bytes) lines.push(`${bytes.acknowledged} bytes acknowledged · ${bytes.missing} known missing bytes · ${bytes.reused} bytes reused`);
  return lines;
}
