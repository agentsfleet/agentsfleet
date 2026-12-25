"use client";

import type { ReactNode } from "react";
import type { DurableTaskStatus } from "@/lib/api/tasks";
import { TaskRunHeading, TASK_RUN_STATE_LABEL } from "./TaskRunHeading";
import { TaskRunProgress, type TaskRunProgressData } from "./TaskRunProgress";
import { TaskConversationCard } from "./TaskConversationCard";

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
      state?: DurableTaskStatus;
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
    const state = row.durableTaskState ?? undefined;
    const last = segments.at(-1);
    if (last?.kind === "task" && last.durableTaskId === id) {
      last.rows = [...last.rows, row];
      if (state !== undefined) last.state = state;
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
  lastConfirmed = false,
  progress,
  children,
}: {
  title: string;
  state?: DurableTaskStatus;
  durableTaskId: string;
  lastConfirmed?: boolean;
  progress?: TaskRunProgressData;
  children: ReactNode;
}) {
  const label = state && (lastConfirmed ? `Last confirmed · ${TASK_RUN_STATE_LABEL[state]}` : TASK_RUN_STATE_LABEL[state]);
  const heading = <TaskRunHeading title={title} state={state} lastConfirmed={lastConfirmed} />;
  return (
    <section
      data-testid="task-run-block"
      data-durable-task-id={durableTaskId}
      aria-label={label ? `${title} · ${label}` : title}
      className="my-sm min-w-0"
    >
      <div className="mb-sm"><TaskConversationCard taskId={durableTaskId} progress={progress}>{heading}{progress && <TaskRunProgress data={progress} state={state} />}</TaskConversationCard></div>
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
