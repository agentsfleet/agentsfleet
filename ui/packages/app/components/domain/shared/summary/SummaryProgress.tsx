"use client";

import { useAuiState } from "@assistant-ui/react";
import { Button } from "@agentsfleet/design-system";
import { ChatCircleTextIcon } from "@phosphor-icons/react/ssr";
import { readRunProgress } from "@/components/domain/activity/tools/presentation/run-progress";

/** Only the latest reply's confirmed plan belongs at the top of this thread. */
export function SummaryProgress({question}: {question: boolean}) {
  const latest = useAuiState(state => state.thread.messages.at(-1));
  const plan = latest?.role === "assistant" ? readRunProgress(latest.content).plan : undefined;
  const completed = plan?.steps.filter(step => step.status === "completed").length ?? 0;
  const current = plan?.steps.find(step => step.status === "in_progress");
  const count = plan && `${completed} of ${plan.steps.length} steps`;
  return <>
    {plan && <Button type="button" variant="ghost" aria-label={current ? `${current.step} ${count} · Show plan` : `Show plan ${count}`} className="summary-plan grid h-auto w-[calc(100%+2px)] justify-stretch gap-[3px] rounded-sm border-0 p-0 text-label text-muted-foreground" onClick={event => {
      const plans = event.currentTarget.closest(".fleet-thread-viewport")?.querySelectorAll<HTMLDetailsElement>(".fleet-thread-log [data-run-plan]");
      const details = plans?.[plans.length - 1];
      if (!details) return;
      details.open = true;
      details.querySelector("summary")?.focus();
    }}>
      <span className="flex min-w-0 items-center justify-between gap-md py-1.5 font-[650]">
        <span className="truncate">{current?.step ?? "Show plan"}</span>
        <strong className="shrink-0 text-[var(--aurora)] tabular-nums">{count}</strong>
      </span>
      <progress className="sr-only" aria-label="Plan completion" value={completed} max={plan.steps.length} />
      <span className="flex gap-1" aria-hidden="true">
        {plan.steps.map((step, index) => <span key={index} className={`h-[5px] flex-1 rounded-sm ${step.status === "completed" ? "bg-[var(--aurora)]" : "bg-border"}`} />)}
      </span>
    </Button>}
    {question && <Button type="button" variant="outline" className="mb-lg w-full text-warning" onClick={event => {
      const viewport = event.currentTarget.closest(".fleet-thread-viewport");
      viewport?.querySelector("#fleet-approvals")?.scrollIntoView({block: "center"});
      viewport?.querySelector<HTMLTextAreaElement>("[data-conversation-footer] textarea")?.focus({preventScroll: true});
    }}><ChatCircleTextIcon size={16} />Review question</Button>}
  </>;
}
