import type { MessageState } from "@assistant-ui/react";
import type { DurableTaskStatus } from "@/lib/api/tasks";
import type { ReactNode } from "react";
import { CheckCircleIcon, CloudArrowUpIcon, ListChecksIcon, TerminalWindowIcon } from "@phosphor-icons/react/ssr";
import { latestDurableTaskActivity, readDurableTaskActivityHistory, type DurableTaskActivity } from "@/lib/task-activity";
import { readToolResult } from "../activity/replies/fleetReplyMessage";
import { readRunProgress } from "../activity/tools/presentation/run-progress";
import { recordedToolState } from "../activity/tools/presentation/tool-call-activity";
import { CELL_STATE } from "../activity/tools/copy/tool-call-copy";
import { TaskActivityDetails } from "./TaskActivityTimeline";

const STOP_REASON = /^Work is blocked because its run ended without a result:\s*(.*?)\s*Resume the task to try again from its last saved progress\.$/su;
const RUN_STOPPED = "Work is blocked because someone stopped its run. Resume the task to go on from its last saved progress.";
const GENERIC_STOP = "The run ended before the goal could be confirmed.";

export function taskStopReason(rawOutcome: string) {
  const outcome = rawOutcome.trim();
  const reason = STOP_REASON.exec(outcome)?.[1]?.trim();
  if (reason) return /[.!?]$/u.test(reason) ? reason : `${reason}.`;
  if (outcome === RUN_STOPPED) return "Someone stopped the run.";
  if (outcome === "Work is blocked because its completion or recovery evidence could not be verified.") return GENERIC_STOP;
  return undefined;
}

export type TaskRunProgressData = {
  content: MessageState["content"];
  activity: unknown;
  outcome: string;
  running: boolean;
  stopped: boolean;
};

export function TaskRunProgress({data, state, saved, children}: {
  data: TaskRunProgressData;
  state?: DurableTaskStatus;
  saved?: boolean;
  children?: ReactNode;
}) {
  const {content, activity: value, running, stopped, outcome} = data;
  const reason = taskStopReason(outcome) ?? content.flatMap(part => part.type === "text" ? [taskStopReason(part.text)] : []).find(Boolean);
  const history = readDurableTaskActivityHistory(value);
  const activity = history ? latestDurableTaskActivity(history) : [];
  const goal = activity.findLast(({progress}) => progress.operation === "goal");
  const failed = content.filter(part => part.type === "tool-call" &&
    recordedToolState(part.toolName, readToolResult(part.result), false) === CELL_STATE.FAILED).length;
  const {plan, toolCount, completedSteps, currentStep} = readRunProgress(content);
  const stepNumber = plan && currentStep ? plan.steps.indexOf(currentStep) + 1 : 0;
  const goalLabel = stopped ? "Didn’t finish" : state === "done" ? "Passed" : !goal ? "Not run yet"
    : goal.progress.phase === "recorded" ? "Recorded" : running ? "In progress" : "Didn’t finish";
  const rows = [
    {icon: ListChecksIcon, label: "Plan", value: plan ? `${completedSteps} of ${plan.steps.length} steps done` : "No plan recorded"},
    {icon: TerminalWindowIcon, label: "Tools", value: `${toolCount} used${failed ? ` · ${failed} didn’t work` : ""}`},
    {icon: CheckCircleIcon, label: "Goal check", value: goalLabel},
  ];
  return <section aria-label="Run progress" className="min-w-0 space-y-md px-md pb-md">
    {stopped && <p className="wrap-anywhere text-label font-semibold leading-label text-foreground">{reason ?? GENERIC_STOP}</p>}
    {running && currentStep && plan && <p className="wrap-anywhere text-label font-semibold leading-label text-foreground">
      <span className="block text-eyebrow font-medium text-muted-foreground">Step {stepNumber} of {plan.steps.length}</span>
      <span>{currentStep.step}</span>
    </p>}
    <div className="flex flex-wrap items-center gap-x-md gap-y-xs">
      <p className="flex min-w-0 items-center gap-xs text-eyebrow leading-eyebrow text-muted-foreground">
        <CloudArrowUpIcon size={14} className="shrink-0" aria-hidden="true" />
        {checkpointStatus(activity, running, Boolean(saved), Boolean(children))}
      </p>
      {children}
    </div>
    <dl className="min-w-0 text-eyebrow leading-eyebrow">
      {rows.map(({icon: Icon, label, value}) => <div key={label} className="grid grid-cols-[max-content_minmax(0,1fr)] gap-md border-t border-border-subtle py-sm">
        <dt className="flex items-center gap-xs text-muted-foreground"><Icon size={14} aria-hidden="true" />{label}</dt>
        <dd className="wrap-anywhere text-right text-foreground">{value}</dd>
      </div>)}
    </dl>
    {history?.items.length ? <TaskActivityDetails items={history.items} /> : null}
  </section>;
}

function checkpointStatus(activity: DurableTaskActivity[], running: boolean, saved: boolean, canRetry: boolean) {
  const transfer = activity.findLast(({progress}) => progress.operation !== "goal")?.progress;
  if (running && transfer?.operation === "restore" && ["preparing", "verifying", "restoring"].includes(transfer.phase)) {
    return "Restoring saved progress";
  }
  if (running && transfer?.operation === "capture" && ["preparing", "scanning", "uploading", "verifying"].includes(transfer.phase)) {
    return "Saving progress";
  }
  const hasSave = saved || activity.some(({progress}) => progress.phase === "saved" || progress.phase === "restored");
  const interrupted = transfer?.operation === "restore" && transfer.phase === "failed";
  if (!hasSave) return interrupted ? "Restore interrupted" : "Progress not saved yet";
  const status = canRetry ? "Progress saved. You can try again from here." : "Progress saved";
  return interrupted ? `Restore interrupted. ${status}` : status;
}
