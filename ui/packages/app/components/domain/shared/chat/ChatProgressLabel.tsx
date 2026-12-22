"use client";

import { useEffect, useState, type ReactNode } from "react";
import { Spinner } from "@agentsfleet/design-system";
import { MS_PER_SECOND } from "@/lib/utils";

export const QUEUED_PROGRESS_LABEL = "Queued";

/** The live label stays accessible while only its visual clock ticks. */
export function ChatProgressLabel({label, startedAtMs, children}: {label: string; startedAtMs?: number; children?: ReactNode}) {
  const [observedAt] = useState(() => Date.now());
  return <span className="inline-flex min-w-0 flex-1 items-center gap-md leading-label">
    <Spinner className="size-3.5 shrink-0" aria-hidden="true" data-chat-spinner="" />
    <span className="flex min-w-0 flex-1 items-baseline gap-md">
      <span className="shrink-0 font-semibold" data-chat-loading="true">{label}</span>
      <span aria-hidden="true" className="shrink-0 text-text-subtle">· <ElapsedSeconds startedAtMs={startedAtMs ?? observedAt} /></span>
      {children}
    </span>
  </span>;
}

function ElapsedSeconds({startedAtMs}: {startedAtMs: number}) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), MS_PER_SECOND);
    return () => clearInterval(timer);
  }, []);
  const seconds = Math.floor(Math.max(0, now - startedAtMs) / MS_PER_SECOND);
  return <span aria-hidden="true" data-waiting-elapsed="" className="tabular-nums">{seconds}s</span>;
}
