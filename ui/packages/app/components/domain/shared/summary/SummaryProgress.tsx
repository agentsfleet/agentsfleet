"use client";

import { useAuiState } from "@assistant-ui/react";
import { Button, WatchSky } from "@agentsfleet/design-system";
import { ChatCircleTextIcon, ListBulletsIcon } from "@phosphor-icons/react/ssr";
import { readRunProgress } from "@/components/domain/activity/tools/presentation/run-progress";

/** Only the latest reply's confirmed plan belongs at the top of this thread. */
export function SummaryProgress({question}: {question: boolean}) {
  const latest = useAuiState(state => state.thread.messages.at(-1));
  const plan = latest?.role === "assistant" && readRunProgress(latest.content).plan;
  const completed = plan && plan.steps.filter(step => step.status === "completed").length;
  return <>
    {(plan || question) && <WatchSky variant="summary" />}
    {plan && <Button type="button" variant="ghost" className="my-md grid h-auto min-h-11 w-full justify-stretch gap-sm rounded-sm text-label text-pulse" onClick={event => {
      const log = event.currentTarget.closest(".fleet-thread-viewport")?.querySelector(".fleet-thread-log");
      const details = Array.from(log?.querySelectorAll<HTMLDetailsElement>("[data-run-plan]") ?? []).at(-1);
      if (!details) return;
      details.open = true;
      details.querySelector("summary")?.focus();
    }}>
      <span className="flex items-center gap-md"><ListBulletsIcon size={16} />Show plan<span className="ml-auto">{completed} of {plan.steps.length} steps</span></span>
      <progress aria-label="Plan completion" value={Number(completed)} max={plan.steps.length} className="h-1 w-full accent-pulse" />
    </Button>}
    {question && <Button type="button" variant="outline" className="mb-lg w-full text-warning" onClick={event => {
      const viewport = event.currentTarget.closest(".fleet-thread-viewport");
      viewport?.querySelector("#fleet-approvals")?.scrollIntoView({block: "center"});
      viewport?.querySelector("textarea")?.focus({preventScroll: true});
    }}><ChatCircleTextIcon size={16} />Review question</Button>}
  </>;
}
