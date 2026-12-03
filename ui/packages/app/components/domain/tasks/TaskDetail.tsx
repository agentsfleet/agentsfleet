"use client";

import type { DurableTaskSummary, DurableTaskDetail as NativeDurableTaskDetail } from "@/lib/api/tasks";
import type { DurableTaskResource } from "./use-task-read";
import { useMemo } from "react";
import { Button } from "@agentsfleet/design-system";
import { CaretRightIcon } from "@phosphor-icons/react/ssr";
import { durableTaskActivityLabel } from "@/lib/task-activity";
import { workActivity } from "../conversation/summary/WorkActivity";
import { useFleetDurableTaskView } from "./FleetTaskProvider";
import { DurableTaskControls } from "./TaskControls";
import { DurableTaskNextStep } from "./TaskNextStep";
import { DurableTaskRepositoryProgress } from "./TaskRepositoryProgress";
import { DurableTaskStatements } from "./TaskStatements";
import { confirmed } from "./use-task-read";

type Props = {workspaceId: string; fleetId: string; task: DurableTaskSummary; onChanged: () => void};

export function DurableTaskDetailView({workspaceId, fleetId, task, onChanged, resource, retry}: Props & {resource: DurableTaskResource<NativeDurableTaskDetail>; retry: () => void}) {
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
    {detail || latest ? <details className="group/task-details">
      <summary className="flex min-h-9 w-fit cursor-pointer list-none items-center gap-xs rounded-sm text-label font-semibold text-muted-foreground hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring pointer-coarse:min-h-11 [&::-webkit-details-marker]:hidden">
        <CaretRightIcon size={14} aria-hidden="true" className="shrink-0 group-open/task-details:rotate-90" />Task details
      </summary>
      <div className="mt-sm space-y-lg">
        {detail ? <>
          <DurableTaskNextStep detail={detail} />
          <DurableTaskStatements workspaceId={workspaceId} fleetId={fleetId} detail={detail} enabled={resource.kind === "ready"}
            readOnly={readOnly === true} onChanged={onChanged} />
          <DurableTaskRepositoryProgress detail={detail} />
        </> : null}
        {latest ? <p className="text-eyebrow text-muted-foreground">Last activity · {durableTaskActivityLabel(latest)}</p> : null}
        {detail ? <dl className="space-y-xs text-eyebrow text-muted-foreground">
          <div className="flex flex-wrap gap-x-md"><dt>Attempts used</dt><dd>{detail.context.usage.runs} of {detail.context.limits.runs}</dd></div>
          <div className="flex flex-wrap gap-x-md"><dt>Recovery point</dt><dd>{detail.context.checkpoint_id ? "Saved" : "None saved"}</dd></div>
        </dl> : null}
      </div>
    </details> : null}
    {detail && !readOnly ? <DurableTaskControls workspaceId={workspaceId} fleetId={fleetId} detail={detail} enabled={resource.kind === "ready"} onChanged={onChanged} /> : null}
  </div>;
}
