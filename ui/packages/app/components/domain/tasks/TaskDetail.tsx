"use client";

import type { DurableTaskSummary, DurableTaskDetail as NativeDurableTaskDetail } from "@/lib/api/tasks";
import type { DurableTaskResource } from "./use-task-read";
import { useMemo } from "react";
import { Button } from "@agentsfleet/design-system";
import { durableTaskActivityLabel } from "@/lib/task-activity";
import { workActivity } from "../conversation/summary/WorkActivity";
import { useFleetDurableTaskView } from "./FleetTaskProvider";
import { DurableTaskNextStep } from "./TaskNextStep";
import { DurableTaskRepositoryProgress } from "./TaskRepositoryProgress";
import { DurableTaskStatements } from "./TaskStatements";
import { confirmed } from "./use-task-read";

type Props = {workspaceId: string; fleetId: string; task: DurableTaskSummary; fallback?: string; onChanged: () => void};

export function DurableTaskDetailView({workspaceId, fleetId, task, fallback, onChanged, resource, retry}: Props & {resource: DurableTaskResource<NativeDurableTaskDetail>; retry: () => void}) {
  const detail = confirmed(resource);
  const view = useFleetDurableTaskView();
  const turns = view?.turns;
  const readOnly = view?.readOnly;
  const latest = useMemo(() => turns ? workActivity(turns, task.id).items.at(-1) : undefined, [turns, task.id]);
  return <div className="space-y-lg wrap-anywhere text-description leading-normal" aria-label={`${task.title} details`}>
    {resource.kind === "loading" ? <output data-chat-loading="true" className="inline-flex items-center gap-xs text-muted-foreground">Loading task details…</output> : null}
    {resource.kind === "failed" ? <div className="space-y-xs text-muted-foreground">
      <output className="block">{detail ? "Couldn’t refresh task details. Last confirmed details are shown." : "Couldn’t load task details."}</output>
      <Button variant="ghost" size="compact" onClick={retry}>Reload details</Button>
    </div> : null}
    <DurableTaskNextStep task={task} resource={resource} fallback={fallback} archived={readOnly === true} />
    {detail ? <>
      <details className="min-w-0">
        <summary className="cursor-pointer rounded-sm py-xs text-label font-medium">Goal and checks</summary>
        <div className="space-y-md pt-sm">
          {detail.context.objective.trim() && detail.context.objective.trim() !== task.title.trim() && <div>
            <h3 className="text-label font-semibold text-text-dim">Goal</h3>
            <p className="whitespace-pre-wrap break-words">{detail.context.objective}</p>
          </div>}
          <DurableTaskStatements workspaceId={workspaceId} fleetId={fleetId} detail={detail} enabled={resource.kind === "ready"}
            readOnly={readOnly === true} onChanged={onChanged} />
        </div>
      </details>
      <DurableTaskRepositoryProgress detail={detail} />
      <dl className="space-y-xs text-eyebrow text-muted-foreground">
        <div className="flex flex-wrap gap-x-md"><dt>Attempts used</dt><dd>{detail.context.usage.runs} of {detail.context.limits.runs}</dd></div>
        <div className="flex flex-wrap gap-x-md"><dt>Recovery point</dt><dd>{detail.context.checkpoint_id ? "Saved" : "None saved"}</dd></div>
      </dl>
    </> : null}
    {latest ? <p className="text-eyebrow text-muted-foreground">Last activity · {durableTaskActivityLabel(latest)}</p> : null}
  </div>;
}
