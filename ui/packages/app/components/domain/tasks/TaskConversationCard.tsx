"use client";

import type { ReactNode } from "react";
import { Accordion, AccordionContent, AccordionItem, AccordionTrigger } from "@agentsfleet/design-system";
import { useFleetDurableTaskView } from "./FleetTaskProvider";
import { useTaskCardLocation } from "./TaskCardLinks";
import { TaskRunHeading } from "./TaskRunHeading";
import { DurableTaskControls } from "./TaskControls";
import { DurableTaskDetailView } from "./TaskDetail";
import { trackingChecks } from "./TaskNextStep";
import { TaskRunProgress, type TaskRunProgressData } from "./TaskRunProgress";
import { confirmed } from "./use-task-read";

/** History retains its reply and tool output regardless of the task disclosure. */
export function TaskConversationCard({taskId, children, progress}: {taskId: string; children?: ReactNode; progress?: TaskRunProgressData}) {
  const view = useFleetDurableTaskView();
  const read = view?.read;
  const page = read && confirmed(read.resource);
  const current = page?.items.find(item => item.id === taskId);
  const resource = (page && read.details.get(taskId)) ?? {kind: "loading", previous: null} as const;
  const detail = confirmed(resource);
  const task = detail && (!current || detail.resource_version >= current.resource_version)
    ? {id: taskId, title: detail.title, status: detail.context.state, resource_version: detail.resource_version} : current;
  const location = useTaskCardLocation(task ? taskId : undefined);
  if (!location || !view || !read || !task) return <>{children}</>;
  const readOnly = !current || view.readOnly === true;
  const lastConfirmed = read.resource.kind !== "ready" || !current && resource.kind !== "ready";
  const controls = detail && !readOnly ? <DurableTaskControls workspaceId={view.workspaceId} fleetId={view.fleetId} detail={detail}
    enabled={resource.kind === "ready" && read.resource.kind === "ready"} onChanged={read.retry} showResumeLabel={Boolean(progress)} /> : null;
  const stoppedControls = progress && (task.status === "blocked" || task.status === "paused");
  const runState = progress?.stopped ? "blocked" : task.status;
  const active = !readOnly && !lastConfirmed && (task.status === "running" || trackingChecks(task, resource));
  return <Accordion type="single" collapsible defaultValue={task.id} className="rounded-md border border-border bg-card bg-linear-[115deg,var(--sky-tint),transparent] px-2.5 summary:px-3.5">
    <AccordionItem data-task-card="" value={task.id} className="border-0">
      <div className="group/task flex min-w-0 flex-wrap items-center [&_fieldset_button]:opacity-100 [&>h3]:min-w-0 [&>h3]:flex-1 [&>h3]:basis-40">
        <AccordionTrigger data-task-heading="" ref={location} className="min-h-4xl gap-md py-md ps-md focus-visible:ring-inset focus-visible:ring-offset-0 max-summary:grid max-summary:grid-cols-[auto_minmax(0,1fr)_auto] max-summary:gap-y-1.5 max-summary:[&>span]:contents max-summary:[&>svg:last-child]:ml-0">
          <TaskRunHeading title={task.title} state={runState} lastConfirmed={lastConfirmed} active={active} />
        </AccordionTrigger>
        {!progress?.stopped && !stoppedControls && controls}
      </div>
      {progress && <TaskRunProgress data={progress} state={progress.state ?? runState}
        saved={Boolean(detail?.context.checkpoint_id)}>{stoppedControls && controls}</TaskRunProgress>}
      <AccordionContent className="border-t border-border-subtle pb-0"><DurableTaskDetailView workspaceId={view.workspaceId} fleetId={view.fleetId} task={task} inline
        resource={resource} retry={read.retryDetails} onChanged={read.retry} readOnly={readOnly} /></AccordionContent>
    </AccordionItem>
  </Accordion>;
}
