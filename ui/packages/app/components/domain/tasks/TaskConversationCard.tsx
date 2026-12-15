"use client";

import type { ReactNode } from "react";
import { Accordion, AccordionContent, AccordionItem, AccordionTrigger } from "@agentsfleet/design-system";
import { useFleetDurableTaskView } from "./FleetTaskProvider";
import { useTaskCardLocation } from "./TaskCardLinks";
import { TaskRunHeading } from "./TaskRunHeading";
import { DurableTaskControls } from "./TaskControls";
import { DurableTaskDetailView } from "./TaskDetail";
import { trackingChecks } from "./TaskNextStep";
import { confirmed } from "./use-task-read";

/** History retains its reply and tool output regardless of the task disclosure. */
export function TaskConversationCard({taskId, children}: {taskId: string; children?: ReactNode}) {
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
  const active = !readOnly && !lastConfirmed && (task.status === "running" || trackingChecks(task, resource));
  return <Accordion type="single" collapsible defaultValue={task.id}>
    <AccordionItem value={task.id}>
      <div className="group/task flex min-w-0 flex-wrap items-start [&>h3]:min-w-0 [&>h3]:flex-1 [&>h3]:basis-40">
        <AccordionTrigger data-task-heading="" ref={location} className="min-h-11 gap-sm py-sm focus-visible:ring-inset focus-visible:ring-offset-0">
          <TaskRunHeading title={task.title} state={task.status} lastConfirmed={lastConfirmed} active={active} />
        </AccordionTrigger>
        {detail && !readOnly ? <DurableTaskControls workspaceId={view.workspaceId} fleetId={view.fleetId} detail={detail}
          enabled={resource.kind === "ready" && read.resource.kind === "ready"} onChanged={read.retry} /> : null}
      </div>
      <AccordionContent><DurableTaskDetailView workspaceId={view.workspaceId} fleetId={view.fleetId} task={task} inline
        resource={resource} retry={read.retryDetails} onChanged={read.retry} readOnly={readOnly} /></AccordionContent>
    </AccordionItem>
  </Accordion>;
}
