"use client";

import type { DurableTaskSummary, DurableTaskDetail as NativeDurableTaskDetail } from "@/lib/api/tasks";
import type { DurableTaskResource } from "./use-task-read";
import { CaretDownIcon, CheckCircleIcon, ClockCounterClockwiseIcon } from "@phosphor-icons/react/ssr";
import { useMemo } from "react";
import { Button } from "@agentsfleet/design-system";
import { durableTaskActivityLabel, latestDurableTaskActivity } from "@/lib/task-activity";
import { workActivity } from "../conversation/summary/WorkActivity";
import { useFleetDurableTaskView } from "./FleetTaskProvider";
import { SummaryTrigger } from "../shared/summary/SummaryRow";
import { DurableTaskNextStep, trackingChecks } from "./TaskNextStep";
import { DurableTaskRepositoryProgress } from "./TaskRepositoryProgress";
import { DurableTaskStatements } from "./TaskStatements";
import { confirmed } from "./use-task-read";

type Props = {workspaceId: string; fleetId: string; task: Pick<DurableTaskSummary, "id" | "title" | "status" | "resource_version">; readOnly?: boolean; inline?: boolean; onChanged: () => void};

const TRAILING_CARET = <CaretDownIcon size={16} className="shrink-0 text-muted-foreground in-open:rotate-180" aria-hidden="true" />;

export function DurableTaskDetailView({workspaceId, fleetId, task, inline, onChanged, resource, retry, readOnly}: Props & {resource: DurableTaskResource<NativeDurableTaskDetail>; retry: () => void}) {
  const detail = confirmed(resource);
  const target = detail?.context.target;
  const pullRequest = target?.kind === "existing_pr" && <Button asChild variant="link" size="sm" wrap className="h-auto p-0 text-left underline">
    <a href={target.url} target="_blank" rel="noopener noreferrer">{target.repository} #{target.number}</a>
  </Button>;
  const view = useFleetDurableTaskView();
  const turns = view?.turns;
  const archived = view?.readOnly === true;
  const tracking = !archived && !readOnly && view?.read?.resource.kind === "ready"
    && trackingChecks(task, resource);
  const latest = useMemo(() => turns ? latestDurableTaskActivity(workActivity(turns, task.id)).at(-1) : undefined, [turns, task.id]);
  const evidence = detail && <div className="space-y-sm">
      {!inline && pullRequest}
      <DurableTaskRepositoryProgress detail={detail} tracking={tracking} />
      <dl className="task-facts space-y-xs text-eyebrow text-muted-foreground">
        <div className="flex flex-wrap gap-x-md"><dt>Attempts used</dt><dd>{detail.context.usage.runs}</dd></div>
        <div className="flex flex-wrap gap-x-md"><dt>Recovery point</dt><dd>{detail.context.checkpoint_id ? "Saved" : "None saved"}</dd></div>
      </dl>
    </div>;
  return <div className={`task-details wrap-anywhere text-description leading-normal ${inline ? "text-muted-foreground [&>details>summary]:min-h-10 pointer-coarse:[&>details>summary]:min-h-11" : "space-y-lg"}`} aria-label={`${task.title} details`}>
    {resource.kind === "loading" ? <output data-chat-loading="true" className="inline-flex items-center gap-xs text-muted-foreground">Loading task details…</output> : null}
    {resource.kind === "failed" ? <div className="space-y-xs text-muted-foreground">
      <output className="block text-error">{detail ? "Couldn’t refresh task details. Last confirmed details are shown." : "Couldn’t load task details."}</output>
      <Button variant="ghost" size="compact" onClick={retry}>Reload details</Button>
    </div> : null}
    <DurableTaskNextStep task={task} resource={resource} archived={archived} tracking={tracking} />
    {detail ? <>
      <details className="min-w-0">
        <SummaryTrigger icon={CheckCircleIcon} trailing={TRAILING_CARET}>Goal and checks</SummaryTrigger>
        <div className={inline ? "space-y-lg ps-2xl pt-sm pb-lg text-foreground" : "space-y-md pt-sm"}>
          {inline && pullRequest}
          {detail.context.objective.trim() && detail.context.objective.trim() !== task.title.trim() && <div>
            <h3 className="text-label font-semibold text-text-dim">Goal</h3>
            <p className="whitespace-pre-wrap break-words">{detail.context.objective}</p>
          </div>}
          <DurableTaskStatements workspaceId={workspaceId} fleetId={fleetId} detail={detail} enabled={resource.kind === "ready" && view?.read?.resource.kind === "ready"}
            readOnly={archived || readOnly === true} onChanged={onChanged} />
        </div>
      </details>
      {inline ? <details>
        <SummaryTrigger icon={ClockCounterClockwiseIcon} trailing={TRAILING_CARET}>Progress and recovery</SummaryTrigger>
        {evidence}
      </details> : evidence}
    </> : null}
    {latest ? <p className="text-eyebrow text-muted-foreground">Last activity · {durableTaskActivityLabel(latest)}</p> : null}
  </div>;
}
