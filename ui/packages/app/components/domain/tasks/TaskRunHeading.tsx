import type { DurableTaskStatus } from "@/lib/api/tasks";
import { StackIcon } from "@phosphor-icons/react/ssr";
import { cn } from "@agentsfleet/design-system";

export const TASK_RUN_STATE_LABEL: Record<DurableTaskStatus, string> = {
  ready: "Queued",
  running: "In progress",
  waiting: "Waiting",
  blocked: "Blocked",
  paused: "Paused",
  done: "Done",
  cancelled: "Canceled",
  exhausted: "Attempts exhausted",
};

const TASK_RUN_STATE_TONE: Record<DurableTaskStatus, string> = {
  ready: "text-muted-foreground",
  running: "text-info",
  waiting: "text-warning",
  blocked: "text-warning",
  paused: "text-warning",
  done: "text-success",
  cancelled: "text-muted-foreground",
  exhausted: "text-warning",
};

export function TaskRunHeading({title, state, lastConfirmed}: {title: string; state?: DurableTaskStatus; lastConfirmed: boolean}) {
  return <span className="flex min-w-0 flex-1 items-baseline gap-sm text-muted-foreground">
    <StackIcon aria-hidden="true" size={16} className="shrink-0 self-center" />
    <span data-testid="task-run-title" className="min-w-0 flex-1 wrap-anywhere text-label font-medium leading-label text-foreground">{title}</span>
    {state && <span data-testid="task-run-state" className={cn("shrink-0 text-eyebrow font-medium leading-eyebrow",
      lastConfirmed ? "text-muted-foreground" : TASK_RUN_STATE_TONE[state])}>{lastConfirmed && "Last confirmed · "}{TASK_RUN_STATE_LABEL[state]}</span>}
  </span>;
}
