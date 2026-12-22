import { FleetMarkdown } from "../../shared/chat/FleetMarkdown";
import type { PlanStatus, PlanStep, ToolCopy } from "./presentation/tool-call-shape";
import { TOOL_BODY } from "./presentation/tool-call-shape";
import { ChangedFiles } from "./FleetToolCallBody";
import { CheckCircleIcon, CircleIcon, CircleNotchIcon } from "@phosphor-icons/react/ssr";
import { cn } from "@agentsfleet/design-system";

const PLAN_STEP = {
  pending: {label: "Pending", icon: CircleIcon, tone: "text-muted-foreground"},
  in_progress: {label: "In progress", icon: CircleNotchIcon, tone: "text-info"},
  completed: {label: "Done", icon: CheckCircleIcon, tone: "text-success"},
} satisfies Record<PlanStatus, {label: string; icon: typeof CircleIcon; tone: string}>;
/** Supplement the recorded JSON where an edit's recorded changes or a plan has its own presentation.
 * Input describes the requested action; its renderer never establishes success. */
export function ToolCallInputPreview({copy}: {copy: ToolCopy}) {
  const body = copy.body;
  if (body.kind === TOOL_BODY.CHANGES) return <ChangedFiles changes={body.changes} />;
  if (body.kind === TOOL_BODY.PLAN) return <PlanChecklist explanation={body.explanation} steps={body.steps} showStatus />;
  return null;
}

export function PlanChecklist({explanation, steps, running = false, showStatus = false}: {
  explanation: string | null; steps: readonly PlanStep[]; running?: boolean; showStatus?: boolean;
}) {
  return <div className="font-sans">
    {explanation ? <FleetMarkdown external preserveBreaks>{explanation}</FleetMarkdown> : null}
    <ol className="my-md">
      {steps.map(({step, status}, index) => {
        const {label, icon: Icon, tone} = PLAN_STEP[status];
        return <li key={index} data-plan-step={status} className="flex items-start gap-md py-sm">
          {status === "pending" ? <span aria-hidden="true" className="mx-xs mt-1 size-3 shrink-0 rounded-full border border-current text-text-dim" />
            : <Icon aria-hidden="true" size={16} weight="bold" className={cn("mt-0.5 size-4 shrink-0", tone, running && status === "in_progress" && "motion-safe:animate-spin")} />}
          <div data-chat-loading={running && status === "in_progress"} className={cn("min-w-0", status === "completed" ? "text-muted-foreground" : "text-foreground")}>
            <FleetMarkdown external preserveBreaks>{step}</FleetMarkdown>
          </div>
          <span className={showStatus ? "ml-auto shrink-0 text-eyebrow text-text-dim" : "sr-only"}>{showStatus ? label : ` (${label})`}</span>
        </li>;
      })}
    </ol>
  </div>;
}
