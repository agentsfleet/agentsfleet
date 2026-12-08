import { CaretDownIcon, ListBulletsIcon, UsersIcon } from "@phosphor-icons/react/ssr";
import { PlanChecklist } from "./FleetToolInputElements";
import type { readRunProgress } from "./presentation/run-progress";
import { SUBAGENT_STATE_LABEL } from "./presentation/subagent-receipt";

const AREA = "my-md min-w-0 border-y border-border-subtle py-xs text-body-sm";
const HEADER = "flex flex-wrap items-center justify-between gap-x-md text-label";
const SUBAGENT_TONE = {
  running: "text-info", done: "text-success", failed: "text-destructive", interrupted: "text-warning", closed: "text-muted-foreground",
};

export function FleetRunProgress({progress, indices, running}: {progress: ReturnType<typeof readRunProgress>; indices?: readonly number[]; running: boolean}) {
  const {plan, agents} = progress;
  return <>
    {plan && (!indices || indices.includes(progress.planIndex)) ? <section aria-label="Plan" className={AREA}>
      <details className="group"><summary className="flex min-h-11 cursor-pointer list-none items-center gap-sm text-label summary:min-h-9">
        <ListBulletsIcon aria-hidden="true" size={16} /><span className="font-semibold text-foreground">Plan</span>
        <span aria-live="polite" className="ml-auto tabular-nums text-muted-foreground">
          {plan.steps.filter(step => step.status === "completed").length}/{plan.steps.length} complete
        </span>
        <CaretDownIcon size={16} aria-hidden="true" className="group-open:rotate-180" />
      </summary>
      <PlanChecklist explanation={plan.explanation} steps={plan.steps} running={running} /></details>
    </section> : null}
    {agents.length > 0 && (!indices || indices.includes(progress.agentsIndex)) ? <section aria-label="Subagents" className={AREA}>
      <ul className="divide-y divide-border-subtle">
        {agents.map(({id, state, assignment, report}) => <li key={id} className="space-y-xs py-xs">
          <div className={HEADER}>
            <span className="inline-flex items-center gap-sm font-medium text-foreground"><UsersIcon size={16} aria-hidden="true" />Subagent {id}</span>
            <span aria-live="polite" className={state === "running" && !running ? "text-muted-foreground" : SUBAGENT_TONE[state]}>
              {state === "running" && !running ? "Outcome unavailable" : SUBAGENT_STATE_LABEL[state]}
            </span>
          </div>
          {assignment ? <p className="whitespace-pre-wrap wrap-anywhere text-muted-foreground">{assignment}</p> : null}
          {report ? <details className="text-muted-foreground">
            <summary className="min-h-11 cursor-pointer py-sm underline-offset-4 hover:underline sm:min-h-9">{state === "failed" ? "Failure details" : "Read hand-back"}</summary>
            <p className="border-l border-border pl-md whitespace-pre-wrap wrap-anywhere text-foreground">{report}</p>
          </details> : null}
        </li>)}
      </ul>
    </section> : null}
  </>;
}
