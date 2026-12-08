"use client";

import { TaskConversationCard } from "./TaskConversationCard";
import { OverflowLabel, panOverflowLabel } from "@/components/shared/OverflowLabel";
import { ArrowUpRightIcon, GitPullRequestIcon } from "@phosphor-icons/react/ssr";
import { Card, Skeleton } from "@agentsfleet/design-system";
import { readDurableTaskActivityHistory } from "@/lib/task-activity";
import { useFleetLinkedWork, useFleetDurableTaskDetails, type FleetDurableTaskReadState } from "./FleetTaskProvider";
import { accessLost, confirmed } from "./use-task-read";

/** An explicit single native task identity binds this reply to a saved PR target. */
export function NativeDurableTaskPrBadge({activity, showTask = false}: {activity: unknown; showTask?: boolean}) {
  const taskId = singleActivityTaskId(activity);
  if (!taskId) return null;
  return <>{showTask && <TaskConversationCard taskId={taskId} />}<TaskPrLink taskId={taskId} /></>;
}

function TaskPrLink({taskId}: {taskId: string}) {
  const details = useFleetDurableTaskDetails();
  const linked = useFleetLinkedWork();
  const resource = details.get(taskId);
  if (linked?.subject && waitingForLinkedWork(linked.read, taskId)) {
    return <output className="mt-xl block" aria-label="Reading linked work"><Skeleton className="h-19.5 w-full rounded-md" aria-hidden="true" /></output>;
  }
  if (!resource) return null;
  const detail = confirmed(resource);
  const target = detail?.context.target;
  if (!detail || target?.kind !== "existing_pr") return null;
  return <Card asChild className="mt-xl flex min-h-19.5 items-center gap-lg rounded-md p-xl">
    <a onKeyDown={panOverflowLabel} href={target.url} target="_blank" rel="noopener noreferrer" className="ph-no-capture ph-no-record"
      aria-label={`Pull request #${target.number} · ${target.repository} · ${detail.title}`}>
      <GitPullRequestIcon size={16} className="shrink-0 text-muted-foreground" aria-hidden="true" />
      <span className="min-w-0 flex-1">
        <OverflowLabel className="text-label font-medium leading-label" title={detail.title}>{detail.title}</OverflowLabel>
        <span className="mt-sm block min-w-0 break-words text-eyebrow font-medium leading-eyebrow text-muted-foreground">
          <span className="shrink-0">Pull request #{target.number}</span><span aria-hidden="true"> · </span>
          <span title={target.repository}>{target.repository}</span>
          {resource.kind !== "ready" ? <span className="shrink-0"> · last confirmed</span> : null}
        </span>
      </span>
      <ArrowUpRightIcon size={16} className="shrink-0 text-muted-foreground" aria-hidden="true" />
    </a>
  </Card>;
}

/** Only the shared reader's selected work can reserve a pending result. */
function waitingForLinkedWork(read: FleetDurableTaskReadState | null, durableTaskId: string): boolean {
  if (!read) return true;
  if (accessLost(read.resource)) return false;
  if (read.resource.kind === "loading" && !confirmed(read.resource)) return true;
  if (!read.references.some(reference => reference.id === durableTaskId)) return false;
  const resource = read.details.get(durableTaskId);
  return !resource || resource.kind === "loading" && !confirmed(resource);
}

function singleActivityTaskId(activity: unknown) {
  const history = readDurableTaskActivityHistory(activity);
  const ids = new Set(history?.items.flatMap(item => item.progress.durable_task_id ? [item.progress.durable_task_id] : []));
  const entry = ids.values().next();
  return entry.done || ids.size > 1 ? undefined : entry.value;
}
