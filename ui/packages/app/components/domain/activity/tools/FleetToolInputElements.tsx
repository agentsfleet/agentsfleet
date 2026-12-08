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
  return <div className="font-sans text-body-sm">
    {explanation ? <p className="mt-xs whitespace-pre-wrap wrap-anywhere text-muted-foreground">{explanation}</p> : null}
    <ol className="mt-sm space-y-xs">
      {steps.map(({step, status}, index) => {
        const {label, icon: Icon, tone} = PLAN_STEP[status];
        return <li key={index} data-plan-step={status} className="flex items-start gap-sm">
          <Icon aria-hidden="true" size={16} className={cn("mt-0.5 shrink-0", tone, running && status === "in_progress" && "motion-safe:animate-spin")} />
          <span className={cn("min-w-0 whitespace-pre-wrap wrap-anywhere", status === "in_progress" ? "font-medium text-foreground" : "text-muted-foreground")}>{step}</span>
          <span className={showStatus ? "ml-auto shrink-0 text-label text-muted-foreground" : "sr-only"}>{showStatus ? label : ` (${label})`}</span>
        </li>;
      })}
    </ol>
  </div>;
}
