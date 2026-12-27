"use client";

import { Accordion, AccordionContent, AccordionItem, AccordionTrigger } from "@agentsfleet/design-system";
import { useFleetDurableTaskView, useFleetTask } from "./FleetTaskProvider";
import { useTaskCardLocation } from "./TaskCardLinks";
import { TaskRunHeading } from "./TaskRunHeading";
import { DurableTaskControls } from "./TaskControls";
import { DurableTaskDetailView } from "./TaskDetail";
import { trackingChecks } from "./TaskNextStep";
import { TaskRunProgress, type TaskRunProgressData } from "./TaskRunProgress";

/** History retains its reply and tool output regardless of the task disclosure. */
export function TaskConversationCard({taskId, messageId, progress}: {taskId: string; messageId?: string; progress?: TaskRunProgressData}) {
  const view = useFleetDurableTaskView();
  const {task, current, resource, read, detail} = useFleetTask(taskId);
  const {location, latest} = useTaskCardLocation(task ? taskId : undefined, messageId);
  // The task snapshot belongs to the newest update. Older runs keep only their own recorded evidence.
  const state = latest ? task?.status : undefined;
  const saved = latest && Boolean(detail?.context.checkpoint_id);
  const showProgress = progress && (progress.stopped || progress.running || Boolean(progress.activity) || progress.content.some(part => part.type === "tool-call"));
  if (!location || !view || !read || !task) {
    if (!progress || !showProgress) return null;
    const run = <TaskRunProgress data={progress} state={state} saved={saved} />;
    if (progress.stopped || progress.running) return run;
    return <details className="my-sm">
      <summary className="cursor-pointer py-sm text-label text-muted-foreground">Run details</summary>
      {run}
    </details>;
  }
  const readOnly = !current || view.readOnly === true;
  const lastConfirmed = read.resource.kind !== "ready" || !current && resource.kind !== "ready";
  const controls = detail && !readOnly ? <DurableTaskControls workspaceId={view.workspaceId} fleetId={view.fleetId} detail={detail}
    enabled={resource.kind === "ready" && read.resource.kind === "ready"} onChanged={read.retry} showResumeLabel={Boolean(showProgress)} /> : null;
  const stoppedControls = showProgress && (state === "blocked" || state === "paused");
  const active = !readOnly && !lastConfirmed && (task.status === "running" || trackingChecks(task, resource));
  return <Accordion type="single" collapsible defaultValue={task.id} className="mb-sm rounded-md border border-border bg-card bg-linear-[115deg,var(--sky-tint),transparent] px-2.5 summary:px-3.5">
    <AccordionItem data-task-card="" value={task.id} className="border-0">
      <div className="group/task flex min-w-0 flex-wrap items-center [&_fieldset_button]:opacity-100 [&>h3]:min-w-0 [&>h3]:flex-1 [&>h3]:basis-40">
        <AccordionTrigger data-task-heading="" ref={location} className="min-h-4xl gap-md py-md ps-md focus-visible:ring-inset focus-visible:ring-offset-0 max-summary:grid max-summary:grid-cols-[auto_minmax(0,1fr)_auto] max-summary:gap-y-1.5 max-summary:[&>span]:contents max-summary:[&>svg:last-child]:ml-0">
          <TaskRunHeading title={task.title} state={task.status} lastConfirmed={lastConfirmed} active={active} />
        </AccordionTrigger>
        {!stoppedControls && controls}
      </div>
      {progress && showProgress && <TaskRunProgress data={progress} state={state} saved={saved}>{stoppedControls && controls}</TaskRunProgress>}
      <AccordionContent className="border-t border-border-subtle pb-0"><DurableTaskDetailView workspaceId={view.workspaceId} fleetId={view.fleetId} task={task} inline
        resource={resource} retry={read.retryDetails} onChanged={read.retry} readOnly={readOnly} /></AccordionContent>
    </AccordionItem>
  </Accordion>;
}
