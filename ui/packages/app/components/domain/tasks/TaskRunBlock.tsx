"use client";

import type { ReactNode } from "react";
import type { DurableTaskStatus } from "@/lib/api/tasks";
import { TaskRunHeading, TASK_RUN_STATE_LABEL } from "./TaskRunHeading";
import { TaskRunProgress, type TaskRunProgressData } from "./TaskRunProgress";
import { TaskConversationCard } from "./TaskConversationCard";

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
