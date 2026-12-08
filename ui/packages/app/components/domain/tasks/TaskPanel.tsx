"use client";

import type { DurableTaskSummary, DurableTaskPage, DurableTaskStatus } from "@/lib/api/tasks";
import type { FleetTurn } from "@/lib/streaming/fleet-stream-row";
import type { Icon } from "@phosphor-icons/react";
import type { DurableTaskResource } from "./use-task-read";
import type { DurableTaskDetails } from "./use-task-details";
import type { FleetDurableTaskProps } from "./FleetTaskProvider";
import { useMemo, useState } from "react";
import { Accordion, AccordionContent, AccordionItem, AccordionTrigger, Button, Section, cn } from "@agentsfleet/design-system";
import { ArchiveBoxIcon, CheckCircleIcon, ClockIcon, DotOutlineIcon, PauseCircleIcon, WarningCircleIcon, XCircleIcon } from "@phosphor-icons/react/ssr";
import { DurableTaskControls } from "./TaskControls";
import { DurableTaskDetailView } from "./TaskDetail";
import { accessLost, confirmed } from "./use-task-read";
import { FleetDurableTaskProvider, useFleetDurableTaskView } from "./FleetTaskProvider";
import { WorkApprovals, WorkChanges, WorkOutputs, WorkSources } from "../conversation/summary/WorkContextSections";
import { RunResources } from "../conversation/summary/RunResources";
import { recordedRunResources } from "../conversation/summary/recorded-run-resources";
import { OverflowLabel, panOverflowLabel } from "@/components/shared/OverflowLabel";
import { SummaryDisclosure } from "../shared/summary/SummaryDisclosure";
import { SUMMARY_ROW } from "../shared/summary/summary-row";
import { WorkSection } from "../shared/summary/WorkSection";

type RowsProps = {workspaceId: string; fleetId: string; tasks: readonly DurableTaskSummary[]; details: DurableTaskDetails; retry: () => void; retryDetails: () => void};
type StatusView = {label: string; Icon: Icon; color: string; next?: string; attention?: true};

const EMPTY_DURABLE_TASKS: readonly DurableTaskSummary[] = [];
const EMPTY_TURNS: readonly FleetTurn[] = [];
const TASK_STATUS: Record<DurableTaskStatus, StatusView> = {
  ready: {label: "Queued", Icon: ClockIcon, color: "text-muted-foreground"},
  running: {label: "In progress", Icon: DotOutlineIcon, color: "text-info"},
  waiting: {label: "Waiting", Icon: ClockIcon, color: "text-warning"},
  blocked: {label: "Blocked", Icon: WarningCircleIcon, color: "text-warning", attention: true, next: "Check the conversation for what’s needed."},
  paused: {label: "Paused", Icon: PauseCircleIcon, color: "text-warning"},
  done: {label: "Done", Icon: CheckCircleIcon, color: "text-success"},
  cancelled: {label: "Canceled", Icon: XCircleIcon, color: "text-muted-foreground"},
  exhausted: {label: "Attempts exhausted", Icon: WarningCircleIcon, color: "text-warning", attention: true, next: "Review the last attempt in the conversation."},
};

/** Standalone consumers share the same owner; the fleet chat supplies it above both surfaces. */
export function DurableTaskPanel({approvalsInChat = false, ...props}: FleetDurableTaskProps & {approvalsInChat?: boolean}) {
  const view = useFleetDurableTaskView();
  const work = <CurrentWork approvalsInChat={approvalsInChat} />;
  return view ? work : <FleetDurableTaskProvider {...props}>{work}</FleetDurableTaskProvider>;
}

function CurrentWork({approvalsInChat}: {approvalsInChat: boolean}) {
  const view = useFleetDurableTaskView();
  const turns = view?.turns ?? EMPTY_TURNS;
  const resources = useMemo(() => {
    const runs = turns.map(recordedRunResources);
    return {rows: runs.flatMap(run => run.rows), previews: [...new Set(runs.flatMap(run => run.previews))]};
  }, [turns]);
  if (!view?.subject) return null;
  const {workspaceId, fleetId, sources, files, read, approvals} = view;
  const page = read ? confirmed(read.resource) : null;
  const tasks = page?.items ?? EMPTY_DURABLE_TASKS;
  return <Section asChild className="block gap-0"><section aria-label="Current work" className="ph-no-capture ph-no-record min-w-0">
    {view.readOnly ? <WorkSection title="Status"><SummaryDisclosure label="Archived" icon={ArchiveBoxIcon}>
      <p>Permanently stopped. This fleet cannot resume.</p>
    </SummaryDisclosure></WorkSection> : null}
    {!view.readOnly && (!read || !accessLost(read.resource)) ? approvalsInChat
      ? approvals && approvals.count > 0 ? <WorkSection title="Needs a response" count={approvals.count} attention>
        <a href="#fleet-approvals" className="text-label underline underline-offset-2">Review in chat</a>
      </WorkSection> : null
      : <WorkApprovals approvals={approvals} scope={{workspaceId, fleetId, subject: view.subject, revision: view.approvalRevision ?? 0}} /> : null}
    {read ? <WorkReadStatus resource={read.resource} retry={read.retry} /> : <WorkLoading />}
    {read && page ? <>
    {tasks.length ? <WorkSection title="Background Tasks"><DurableTaskRows workspaceId={workspaceId} fleetId={fleetId} tasks={tasks}
      details={read.details} retry={read.retry} retryDetails={read.retryDetails} /></WorkSection> : null}
    <WorkChanges turns={turns} repositories={view.changeRepositories} />
    <WorkOutputs previews={resources.previews} details={read.details} expectedDetails={read.references.length} hideEmpty={turns.length > 0} />
    <RunResources rows={resources.rows} />
    <WorkSources sources={sources} files={files} turns={turns} />
    </> : null}
  </section></Section>;
}

function WorkLoading() {
  return <output data-chat-loading="true" className="inline-flex items-center gap-xs text-eyebrow text-muted-foreground not-last:mb-md">Reading current work…</output>;
}

function WorkReadStatus({resource, retry}: {resource: DurableTaskResource<DurableTaskPage>; retry: () => void}) {
  if (resource.kind === "loading") return <WorkLoading />;
  if (resource.kind === "ready") return null;
  return <SummaryDisclosure label={resource.previous ? "Last confirmed work" : "Current work unavailable"}>
    {resource.previous ? <p>Couldn’t refresh current work. Last confirmed progress is shown.</p> : null}
    <Button variant="ghost" size="compact" onClick={retry}>Reload current work</Button>
  </SummaryDisclosure>;
}

function DurableTaskRows({workspaceId, fleetId, tasks, details, retry, retryDetails}: RowsProps) {
  const ordered = tasks.toSorted((a, b) => Number(Boolean(TASK_STATUS[b.status].attention)) - Number(Boolean(TASK_STATUS[a.status].attention)));
  const readOnly = useFleetDurableTaskView()?.readOnly;
  const [selected, setSelected] = useState("");
  if (selected && !tasks.some(task => task.id === selected)) setSelected("");
  return <Accordion type="single" collapsible value={selected} onValueChange={setSelected}>
    {ordered.map(task => {
      const status = TASK_STATUS[task.status];
      const resource = details.get(task.id) ?? {kind: "loading", previous: null} as const;
      const detail = confirmed(resource);
      return <AccordionItem key={task.id} value={task.id} className="border-0">
        <div className="group/task flex min-w-0 items-start [&>h3]:min-w-0 [&>h3]:flex-1">
          <AccordionTrigger onKeyDown={panOverflowLabel} className={cn(SUMMARY_ROW, "min-h-9 rounded-sm py-sm text-label leading-label hover:bg-muted focus-visible:ring-inset focus-visible:ring-offset-0 pointer-coarse:min-h-11 [&>svg:last-child]:ml-0")}>
            <span className={cn("shrink-0", status.color)}><status.Icon size={16} aria-hidden="true" /></span>
            <OverflowLabel className="min-w-0 flex-1 font-medium" title={task.title}>{task.title}</OverflowLabel>
            <span className={cn("shrink-0 whitespace-nowrap text-eyebrow leading-eyebrow", status.color)}>{status.label}</span>
          </AccordionTrigger>
          {detail && !readOnly ? <DurableTaskControls workspaceId={workspaceId} fleetId={fleetId} detail={detail}
            enabled={resource.kind === "ready"} onChanged={retry} /> : null}
        </div>
        <AccordionContent className="pb-lg pt-sm"><DurableTaskDetailView workspaceId={workspaceId} fleetId={fleetId}
          task={task} fallback={status.next} onChanged={retry} resource={resource} retry={retryDetails} /></AccordionContent>
      </AccordionItem>;
    })}
  </Accordion>;
}
