import { CaretDownIcon, ListBulletsIcon, UsersIcon } from "@phosphor-icons/react/ssr";
import { SubagentText } from "./SubagentText";
import { PlanChecklist } from "./FleetToolInputElements";
import type { readRunProgress } from "./presentation/run-progress";
import { SUBAGENT_STATE_LABEL } from "./presentation/subagent-receipt";

const AREA = "my-lg min-w-0 text-conversation leading-conversation";
const PROGRESS_DISCLOSURE = "flex w-full min-h-11 cursor-pointer list-none items-center gap-md text-label text-muted-foreground hover:text-foreground focus-visible:text-foreground pointer-coarse:min-h-11";
const HEADER = "flex items-center justify-between gap-md";
const SUBAGENT_TONE = {
  running: "text-info", done: "text-success", failed: "text-fleet-failure", interrupted: "text-warning", closed: "text-muted-foreground",
};

export function FleetRunProgress({progress, indices, running, turnId}: {turnId?: string; progress: ReturnType<typeof readRunProgress>; indices?: readonly number[]; running: boolean}) {
  const {plan, agents} = progress;
  const completed = plan?.steps.filter(step => step.status === "completed").length ?? 0;
  return <>
    {plan && (!indices || indices.includes(progress.planIndex)) ? <section aria-label="Plan" className={AREA}>
      <details data-run-plan className="group"><summary className={`${PROGRESS_DISCLOSURE} px-3.5 font-semibold summary:min-h-9`}>
        <ListBulletsIcon aria-hidden="true" size={16} /><span>Plan</span>
        <span aria-hidden="true" className="ms-md h-sm min-w-0 flex-1 overflow-hidden rounded-full bg-border">
          <span className="block h-full bg-[var(--aurora)]" style={{width: `${100 * completed / plan.steps.length}%`}} />
        </span>
        <span aria-live="polite" data-chat-loading={running && plan.steps.some(step => step.status === "in_progress")} className="text-eyebrow tabular-nums text-[var(--aurora)]">
          {completed}/{plan.steps.length} complete
        </span>
        <CaretDownIcon size={16} aria-hidden="true" className="group-open:rotate-180" />
      </summary>
      <div className="ps-2xl pb-lg [&_ol]:my-0 [&_ol]:px-lg"><PlanChecklist explanation={plan.explanation} steps={plan.steps} running={running} /></div></details>
    </section> : null}
    {agents.length > 0 && (!indices || indices.includes(progress.agentsIndex)) ? <section aria-label="Subagents" className={AREA}>
      <ul className="divide-y divide-border-subtle">
        {agents.map(({id, state, assignment, report, assignmentCallId, reportCallId}) => <li key={id} className="min-w-0 border-s-2 border-[var(--mention)] px-3.5 py-xs">
          <div className={HEADER}>
            <span className="inline-flex items-center gap-md font-semibold text-[var(--mention)]"><UsersIcon size={16} className="shrink-0" aria-hidden="true" />Subagent {id}</span>
            <span aria-live="polite" data-chat-loading={running && state === "running"} className={`shrink-0 text-eyebrow ${state === "running" && !running ? "text-muted-foreground" : SUBAGENT_TONE[state]}`}>
              {state === "running" && !running ? "Outcome unavailable" : SUBAGENT_STATE_LABEL[state]}
            </span>
          </div>
          {assignment ? <SubagentText text={assignment} field="assignment" turnId={turnId} callId={assignmentCallId} /> : null}
          {report ? <details className="group/report">
            <summary className={`${PROGRESS_DISCLOSURE} summary:min-h-8`}><span className="flex-1">{state === "failed" ? "Failure details" : "Read hand-back"}</span><CaretDownIcon size={16} className="group-open/report:rotate-180" aria-hidden="true" /></summary>
            <div className="my-sm border-s border-border ps-md"><SubagentText text={report} field="report" turnId={turnId} callId={reportCallId} /></div>
          </details> : null}
        </li>)}
      </ul>
    </section> : null}
  </>;
}
