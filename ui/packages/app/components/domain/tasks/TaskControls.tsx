"use client";

import { useEffect, useRef, useState } from "react";
import { ClockClockwiseIcon, PauseIcon, PlayIcon, StopIcon } from "@phosphor-icons/react/ssr";
import { Button, cn } from "@agentsfleet/design-system";
import { controlDurableTask, type DurableTaskChange, type DurableTaskControl, type DurableTaskDetail } from "@/lib/api/tasks";

type Props = {workspaceId: string; fleetId: string; detail: DurableTaskDetail; enabled: boolean; onChanged: () => void; showResumeLabel?: boolean};
type Action = {state: DurableTaskControl; label: string};
type Status = {kind: "idle" | "confirmed"} | {kind: "sending"; label: string} | {kind: "failed"; message: string};

export function DurableTaskControls({workspaceId, fleetId, detail, enabled, onChanged, showResumeLabel}: Props) {
  const [status, setStatus] = useState<Status>({kind: "idle"});
  const active = useRef<AbortController | null>(null);
  useEffect(() => () => active.current?.abort(), []);
  useEffect(() => {setStatus(previous => previous.kind === "sending" ? previous : {kind: "idle"});}, [detail]);
  const terminal = ["done", "cancelled"].includes(detail.context.state);
  if (terminal) return null;
  const cancel: Action = {state: "cancelled", label: "Cancel"};
  const tryAgain = showResumeLabel && detail.context.state === "blocked";
  const canResume = detail.context.state === "paused" || detail.context.state === "blocked";
  const actions: Action[] = canResume
    ? [{state: "ready", label: tryAgain ? "Try again" : "Resume"}, cancel]
    : [{state: "paused", label: "Pause"}];
  const change = async (action: Action, button: HTMLButtonElement): Promise<void> => {
    if (active.current || !enabled || !detail.etag || status.kind !== "idle") return;
    const pending = new AbortController();
    active.current = pending;
    setStatus({kind: "sending", label: tryAgain && action.state === "ready" ? "Trying again" : action.label});
    const result = await controlDurableTask(workspaceId, fleetId, detail, action.state, pending.signal);
    active.current = null;
    if (pending.signal.aborted) return;
    if (result.kind === "confirmed") {
      // A confirmed transition may remove the activated control. Keep keyboard focus on its task.
      if (document.activeElement === button) {
        (button.closest("[data-task-card]") ?? button.closest("fieldset")?.parentElement)?.querySelector<HTMLButtonElement>("[data-task-heading]")?.focus({preventScroll: true});
      }
      setStatus({kind: "confirmed"});
      onChanged();
    } else {setStatus({kind: "failed", message: failure(result)});}
  };
  const needsRefresh = status.kind === "failed" || !detail.etag;
  return <fieldset className={cn("m-0 min-w-0 max-w-full self-center border-0 p-0", needsRefresh && "basis-full")}
    data-pausable={!canResume && !needsRefresh && status.kind === "idle"} aria-label={`Controls for ${detail.title}`}>
    <div className="flex flex-wrap items-center justify-end gap-xs">
      {actions.map(action => {
        const Glyph = action.state === "ready" ? tryAgain ? ClockClockwiseIcon : PlayIcon : action.state === "paused" ? PauseIcon : StopIcon;
        const labeled = showResumeLabel && action.state === "ready";
        return <Button key={action.state} type="button" variant={labeled ? "link" : "ghost"} size={labeled ? "sm" : "icon-sm"} aria-label={action.label} title={action.label}
          className={`${labeled ? "min-h-8 px-sm text-primary pointer-coarse:min-h-11" : "size-9 max-sm:size-11 pointer-coarse:size-11"} ${canResume ? "" : "pointer-fine:opacity-0 group-hover/task:opacity-100 group-focus-within/task:opacity-100 focus-visible:opacity-100"}`}
          disabled={!enabled || !detail.etag || status.kind === "failed" || status.kind === "confirmed"} aria-disabled={status.kind === "sending" || undefined}
          onClick={event => {void change(action, event.currentTarget);}}>
          <Glyph size={14} weight={labeled ? "regular" : "fill"} aria-hidden="true" />
          {labeled && action.label}
        </Button>;
      })}
      {status.kind === "sending" ? <output data-chat-loading="true" className="inline-flex items-center gap-xs text-eyebrow text-muted-foreground">{status.label}…</output> : null}
      {needsRefresh ? <Button variant="ghost" size="sm" className="max-w-full whitespace-normal" onClick={onChanged}>Refresh progress</Button> : null}
    </div>
    {status.kind === "failed" ? <output className="block text-eyebrow text-error">{status.message}</output> : null}
  </fieldset>;
}

function failure(result: Extract<DurableTaskChange, {kind: "failed"}>): string {
  switch (result.reason) {
    case "access": return "You don’t have access to change this work. Sign in or ask a workspace owner.";
    case "changed": return "This work changed. Refresh its progress before choosing an action.";
    case "limited": return "The work reached a limit. Its progress has been retained.";
    case "invalid":
    case "unconfirmed": return "The change could not be confirmed. Refresh progress before trying again.";
  }
}
