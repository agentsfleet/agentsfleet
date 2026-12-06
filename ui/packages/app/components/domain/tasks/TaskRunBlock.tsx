"use client";

import type { ReactNode } from "react";
import type { DurableTaskStatus } from "@/lib/api/tasks";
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

export type TaskRunRow = {
  id: string;
  durableTaskId?: string | null;
  durableTaskTitle?: string | null;
  durableTaskState?: DurableTaskStatus | null;
  createdAt: Date;
};

export type TaskRunSegment<T extends TaskRunRow> =
  | {
      kind: "task";
      key: string;
      durableTaskId: string;
      title: string;
      state: DurableTaskStatus;
      rows: readonly T[];
    }
  | { kind: "plain"; key: string; row: T };

/**
 * Orders rows chronologically and groups consecutive rows belonging to the
 * same task into one labelled block while interleaving different tasks by time
 * and leaving non-task rows unwrapped.
 */
export function groupTaskRunRows<T extends TaskRunRow>(
  rows: readonly T[],
): TaskRunSegment<T>[] {
  const ordered = rows
    .map((row, index) => ({ row, index }))
    .toSorted(
      (left, right) =>
        left.row.createdAt.getTime() - right.row.createdAt.getTime() ||
        left.index - right.index,
    )
    .map(({ row }) => row);

  const segments: TaskRunSegment<T>[] = [];
  for (const row of ordered) {
    const id = row.durableTaskId?.trim();
    const title = row.durableTaskTitle?.trim();
    if (!id || !title) {
      segments.push({ kind: "plain", key: row.id, row });
      continue;
    }
    const state: DurableTaskStatus = row.durableTaskState ?? "running";
    const last = segments.at(-1);
    if (last?.kind === "task" && last.durableTaskId === id) {
      last.rows = [...last.rows, row];
      last.state = state;
      continue;
    }
    segments.push({
      kind: "task",
      key: `${id}:${row.id}`,
      durableTaskId: id,
      title,
      state,
      rows: [row],
    });
  }
  return segments;
}

export function TaskRunBlock({
  title,
  state,
  durableTaskId,
  children,
}: {
  title: string;
  state: DurableTaskStatus;
  durableTaskId?: string;
  children: ReactNode;
}) {
  const label = TASK_RUN_STATE_LABEL[state];
  return (
    <section
      data-testid="task-run-block"
      data-durable-task-id={durableTaskId}
      aria-label={`${title} · ${label}`}
      className="my-sm rounded-md border border-border bg-surface px-lg py-md"
    >
      <header className="mb-sm flex items-center justify-between gap-md border-b border-border pb-xs">
        <span
          data-testid="task-run-title"
          className="min-w-0 truncate text-label font-medium leading-label text-foreground"
        >
          {title}
        </span>
        <span
          data-testid="task-run-state"
          className={cn(
            "shrink-0 whitespace-nowrap text-eyebrow font-medium leading-eyebrow",
            TASK_RUN_STATE_TONE[state],
          )}
        >
          {label}
        </span>
      </header>
      <div className="space-y-sm">{children}</div>
    </section>
  );
}

export function TaskRunList<T extends TaskRunRow>({
  rows,
  renderRow,
}: {
  rows: readonly T[];
  renderRow: (row: T) => ReactNode;
}) {
  return (
    <>
      {groupTaskRunRows(rows).map((segment) =>
        segment.kind === "task" ? (
          <TaskRunBlock
            key={segment.key}
            durableTaskId={segment.durableTaskId}
            title={segment.title}
            state={segment.state}
          >
            {segment.rows.map((row) => (
              <div key={row.id}>{renderRow(row)}</div>
            ))}
          </TaskRunBlock>
        ) : (
          <div key={segment.key}>{renderRow(segment.row)}</div>
        ),
      )}
    </>
  );
}
