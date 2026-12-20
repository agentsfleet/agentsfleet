"use client";

import { useMemo } from "react";
import { CONTEXT_STATE, readContextProgress } from "@/lib/context-progress";

export const CONTEXT_LABEL = {
  [CONTEXT_STATE.summarizing]: "Compacting conversation context",
  [CONTEXT_STATE.resuming]: "Continuing…",
  [CONTEXT_STATE.interrupted]: "Context compaction interrupted.",
} as const;

/** Metadata announces the operation; generated notes stay on the server. */
export function ContextProgressStatus({ value }: { value: unknown }) {
  const progress = useMemo(() => readContextProgress(value), [value]);
  if (!progress) return null;
  const summarizing = progress.state === CONTEXT_STATE.summarizing;
  return <output aria-live="polite" aria-atomic="true" className="block min-w-0 text-conversation leading-conversation text-muted-foreground">
    <span data-chat-loading={summarizing}>{CONTEXT_LABEL[progress.state]}</span>
    {summarizing && <small className="block text-eyebrow text-text-subtle">Summarizing earlier messages.</small>}
  </output>;
}
