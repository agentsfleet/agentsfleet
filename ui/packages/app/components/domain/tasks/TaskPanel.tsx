"use client";

import type { DurableTaskDetail, DurableTaskSummary, DurableTaskPage, DurableTaskStatus } from "@/lib/api/tasks";
import { latestServerTurn } from "@/lib/turns/run-summary";
import { OUTCOME, TURN_STATUS, failureSentenceFor } from "@/lib/turns/turn-summary";
import { FailureInSummary } from "../shared/summary/SummaryProgress";
import { turnOutcome } from "../activity/messages/fleetFailureCopy";
import type { FleetTurn } from "@/lib/streaming/fleet-stream-row";
import type { ReactNode } from "react";
import type { DurableTaskResource } from "./use-task-read";
import type { DurableTaskDetails } from "./use-task-details";
import type { FleetDurableTaskProps } from "./FleetTaskProvider";
import { use, useMemo, useState } from "react";
import { Accordion, AccordionContent, AccordionItem, AccordionTrigger, Button, Section, cn } from "@agentsfleet/design-system";
import { ArchiveBoxIcon, CaretRightIcon, StackIcon, TerminalWindowIcon } from "@phosphor-icons/react/ssr";
import { usePendingFleetRequest } from "@/components/domain/approvals/FleetQuestionPresentation";
import { revealTaskCard, revealUpdate, useTaskCardLocation, useTaskCardLocations, type TaskUpdate } from "./TaskCardLinks";
import { TaskReplyButton } from "./TaskReply";
import { DurableTaskControls } from "./TaskControls";
import { DurableTaskDetailView } from "./TaskDetail";
import { trackingChecks } from "./TaskNextStep";
import { accessLost, confirmed } from "./use-task-read";
import { FleetDurableTaskProvider, useFleetDurableTaskView } from "./FleetTaskProvider";
import { useFleetListCommands } from "../fleet/FleetListsProvider";
import { WorkApprovals, WorkOutputs, WorkSources } from "../conversation/summary/WorkContextSections";
import { RunResources } from "../conversation/summary/RunResources";
import { recordedRunResources } from "../conversation/summary/recorded-run-resources";
import { SummaryItems } from "../shared/summary/SummaryPreview";
import { SummaryRowContent } from "../shared/summary/SummaryRow";
import { panOverflowLabel } from "@/components/shared/OverflowLabel";
import { SummaryDisclosure } from "../shared/summary/SummaryDisclosure";
import { SUMMARY_ICON, SUMMARY_ROW } from "../shared/summary/summary-row";
import { WorkSection } from "../shared/summary/WorkSection";

type RowsProps = {workspaceId: string; fleetId: string; tasks: readonly DurableTaskSummary[]; details: DurableTaskDetails; retry: () => void; retryDetails: () => void};
type StatusView = {label: string; attention?: true};

const EMPTY_DURABLE_TASKS: readonly DurableTaskSummary[] = [];
const EMPTY_TURNS: readonly FleetTurn[] = [];
const TASK_STATUS: Record<DurableTaskStatus, StatusView> = {
  ready: {label: "Queued"},
  running: {label: "In progress"},
  waiting: {label: "Waiting"},
  blocked: {label: "Blocked", attention: true},
  paused: {label: "Paused"},
  done: {label: "Done"},
  cancelled: {label: "Canceled"},
};

/** Standalone consumers share the same owner; the fleet chat supplies it above both surfaces. */
export function DurableTaskPanel({approvalsInChat = false, lists, ...props}: FleetDurableTaskProps & {approvalsInChat?: boolean; lists?: ReactNode}) {
  const view = useFleetDurableTaskView();
  const work = <CurrentWork approvalsInChat={approvalsInChat} lists={lists} />;
  return view ? work : <FleetDurableTaskProvider {...props}>{work}</FleetDurableTaskProvider>;
}

function CurrentWork({approvalsInChat, lists}: {approvalsInChat: boolean; lists?: ReactNode}) {
  const view = useFleetDurableTaskView();
  const hasListControls = useFleetListCommands();
  const pendingCount = view?.approvals?.count ?? 0;
  const pendingRequest = usePendingFleetRequest(pendingCount);
  const reportedFailure = use(FailureInSummary);
  const turns = view?.turns ?? EMPTY_TURNS;
  const resources = useMemo(() => {
    const runs = turns.map(recordedRunResources);
    return {rows: runs.flatMap(run => run.rows), previews: [...new Set(runs.flatMap(run => run.previews))]};
  }, [turns]);
  if (!view?.subject) return null;
  const {workspaceId, fleetId, sources, files, read, approvals} = view;
  const page = read ? confirmed(read.resource) : null;
  const tasks = page?.items ?? EMPTY_DURABLE_TASKS;
  const latest = latestServerTurn(turns);
  const savedWork = <>
    {read ? <WorkReadStatus resource={read.resource} retry={read.retry} /> : <WorkLoading />}
    {read && page ? <>
    {tasks.length ? <WorkSection title="Durable tasks" heading="Current work"><DurableTaskRows workspaceId={workspaceId} fleetId={fleetId} tasks={tasks}
      details={read.details} retry={read.retry} retryDetails={read.retryDetails} /></WorkSection> : null}
    {resources.rows.length > 0 && <details className="group/activity">
      <summary className={`${SUMMARY_ROW} cursor-pointer list-none rounded-sm font-semibold focus-visible:outline-2 focus-visible:outline-ring [&::-webkit-details-marker]:hidden`}>
        <TerminalWindowIcon className={SUMMARY_ICON} aria-hidden="true" /><span>Run activity</span>
        <span className="ml-auto text-eyebrow tabular-nums text-text-dim">{resources.rows.length}</span>
        <CaretRightIcon className={`${SUMMARY_ICON} group-open/activity:rotate-90`} aria-hidden="true" />
      </summary>
      <RunResources rows={resources.rows} />
    </details>}
    <WorkOutputs previews={resources.previews} details={read.details} expectedDetails={read.references.length} hideEmpty
      turns={turns} repositories={view.changeRepositories} />
    {(!lists || !hasListControls) && <WorkSources sources={sources} files={files} turns={turns} />}
    </> : null}
  </>;
  return <><Section asChild className="block gap-0"><section aria-label="Current work" data-has-tasks={tasks.length > 0 || undefined} className="ph-no-capture ph-no-record min-w-0">
    {view.readOnly ? <WorkSection title="Status"><SummaryDisclosure tone="neutral" label="Archived" icon={ArchiveBoxIcon}>
      <p>Permanently stopped. This fleet cannot resume.</p>
      {savedWork}
    </SummaryDisclosure></WorkSection> : <>
    {page && latest?.status === TURN_STATUS.FLEET_ERROR && latest.id !== reportedFailure && !latest.replyRecovering ? <WorkSection title="Needs attention" tone="failure">
      <SummaryDisclosure tone="failure" label={latest.failureLabel ? failureSentenceFor(latest.failureLabel) : OUTCOME.FAILED}>
        <p>{turnOutcome(latest) || OUTCOME.FAILED}</p>
        {latest.role !== "system" ? <a className="underline underline-offset-2" href={`#fleet-failure-${latest.id}`}>Review in conversation</a> : null}
      </SummaryDisclosure>
    </WorkSection> : null}
    {(!read || !accessLost(read.resource)) ? approvalsInChat
      ? pendingRequest ? <WorkSection title="Needs a response" count={pendingCount || undefined} tone="attention">
        <div className="flex items-center justify-between gap-md">
          <a href="#fleet-approvals" className="inline-flex items-center gap-sm text-label leading-label text-pulse hover:underline">
            Review in chat<CaretRightIcon size={14} aria-hidden="true" />
          </a>
          <span className="text-eyebrow leading-eyebrow text-attention">Pending</span>
        </div>
      </WorkSection> : null
      : <WorkApprovals approvals={approvals} scope={{workspaceId, fleetId, subject: view.subject, revision: view.approvalRevision ?? 0}} /> : null}
    {savedWork}
    </>}
  </section></Section>{!view.readOnly && lists}</>;
}

function WorkLoading() {
  return <output data-chat-loading="true" className="inline-flex items-center gap-xs text-eyebrow text-muted-foreground not-last:mb-md">Reading current work…</output>;
}

function WorkReadStatus({resource, retry}: {resource: DurableTaskResource<DurableTaskPage>; retry: () => void}) {
  if (resource.kind === "loading") return <WorkLoading />;
  if (resource.kind === "ready") return null;
  return <SummaryDisclosure tone="attention" label={resource.previous ? "Last confirmed work" : "Current work unavailable"}>
    {resource.previous ? <p>Couldn’t refresh current work. Last confirmed progress is shown.</p> : null}
    <Button variant="ghost" size="compact" onClick={retry}>Reload current work</Button>
  </SummaryDisclosure>;
}

function orderTasks(tasks: RowsProps["tasks"], details: RowsProps["details"]) {
  return tasks.map(task => {
    const resource = details.get(task.id);
    if (resource?.kind !== "ready" || resource.value.resource_version <= task.resource_version) return task;
    const detail = resource.value;
    return {...task, title: detail.title, status: detail.context.state, resource_version: detail.resource_version};
  }).sort((a, b) => Number(Boolean(TASK_STATUS[b.status].attention)) - Number(Boolean(TASK_STATUS[a.status].attention)));
}

function DurableTaskRows({workspaceId, fleetId, tasks, details, retry, retryDetails}: RowsProps) {
  const ordered = orderTasks(tasks, details);
  const locations = useTaskCardLocations();
  const view = useFleetDurableTaskView();
  const readOnly = view?.readOnly;
  const [selected, setSelected] = useState("");
  const openTask = selected ? ordered.find(task => task.id === selected) : undefined;
  // Reserve the editor until it closes, even if the first linked reply arrives.
  const {heading: editor} = useTaskCardLocation(openTask?.id);
  if (selected && !openTask) setSelected("");
  return <SummaryItems kind="tasks" items={ordered} keepVisible={openTask}>{visible => <Accordion type="single" collapsible value={selected} onValueChange={setSelected}>
    {visible.map(task => {
      const status = TASK_STATUS[task.status];
      const showStatus = status.attention || task.status === "waiting" || task.status === "paused";
      const resource = details.get(task.id) ?? {kind: "loading", previous: null} as const;
      const detail = confirmed(resource);
      const active = !readOnly && view?.read?.resource.kind === "ready" && (task.status === "running" || trackingChecks(task, resource));
      const links = locations?.get(task.id);
      const location = links?.find(entry => "heading" in entry)?.heading;
      const latest = links?.findLast(entry => "node" in entry);
      const reply = !readOnly && <TaskReplyButton taskId={task.id} title={task.title} messageId={latest?.messageId} />;
      const title = <SummaryRowContent icon={StackIcon} title={task.title} labelClassName="task-label font-[650] leading-label" trailing={
        <span data-chat-loading={active} className={cn(showStatus ? "shrink-0 text-eyebrow font-normal leading-eyebrow" : "sr-only", status.attention ? "text-attention" : "text-muted-foreground")}>{status.label}</span>
      }>{task.title}</SummaryRowContent>;
      if (location && location !== editor) return <div key={task.id} className="min-w-0 pb-md">
        <Button variant="ghost" size="compact" title={`${task.title} · ${status.label}`} onKeyDown={panOverflowLabel} onClick={() => revealTaskCard(location)}
          className={cn(SUMMARY_ROW, "w-full justify-start rounded-chip px-0 text-left text-foreground")}>
          {title}
          <CaretRightIcon className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
        </Button>
        <TaskUpdateSummary task={task} detail={detail} latest={latest}>{reply}</TaskUpdateSummary>
      </div>;
      return <AccordionItem key={task.id} value={task.id} className="border-0">
        <div className="summary-task-row group/task relative flex min-w-0 flex-wrap items-start [&>h3]:min-w-0 [&>h3]:flex-1 [&>h3]:basis-40">
          <AccordionTrigger ref={task === openTask ? editor : undefined} data-task-heading="" title={`${task.title} · ${status.label}`} onKeyDown={panOverflowLabel} className={cn(SUMMARY_ROW, "rounded-chip py-sm hover:bg-muted focus-visible:ring-inset focus-visible:ring-offset-0 [&>svg:last-child]:ml-0")}>
            {title}
          </AccordionTrigger>
          {detail && !readOnly ? <DurableTaskControls workspaceId={workspaceId} fleetId={fleetId} detail={detail}
            enabled={resource.kind === "ready" && view?.read?.resource.kind === "ready"} onChanged={retry} /> : null}
        </div>
        {reply}
        <AccordionContent className="pb-md pt-sm pl-6"><DurableTaskDetailView workspaceId={workspaceId} fleetId={fleetId}
          task={task} onChanged={retry} resource={resource} retry={retryDetails} /></AccordionContent>
      </AccordionItem>;
    })}
  </Accordion>}</SummaryItems>;
}

function TaskUpdateSummary({task, detail, latest, children}: {
  task: DurableTaskSummary; detail: DurableTaskDetail | null; latest?: TaskUpdate; children: ReactNode;
}) {
  const context = detail?.context;
  return <div className="space-y-sm ps-6 text-description text-muted-foreground">
    {context?.objective && context.objective !== task.title && <p className="line-clamp-3 wrap-anywhere">{context.objective}</p>}
    {context && <p>{context.usage.runs} {context.usage.runs === 1 ? "run" : "runs"}{context.checkpoint_id && " · Progress saved"}</p>}
    {latest?.answer && <p className="line-clamp-3 wrap-anywhere text-foreground">{latest.answer}</p>}
    <div className="flex flex-wrap items-center gap-x-lg">
      {latest && <Button variant="link" size="compact" aria-description={task.title} className="min-h-9 px-0 pointer-coarse:min-h-11" onClick={() => revealUpdate(latest.node)}>
        Latest update<CaretRightIcon size={16} aria-hidden="true" />
      </Button>}
      {children}
    </div>
  </div>;
}
