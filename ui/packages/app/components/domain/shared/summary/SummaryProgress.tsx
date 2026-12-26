"use client";

import { createContext, type ReactNode } from "react";
import { useAuiState } from "@assistant-ui/react";
import { Button } from "@agentsfleet/design-system";
import { ChatCircleTextIcon } from "@phosphor-icons/react/ssr";
import { WorkSection } from "./WorkSection";
import { STATUS_AGENT_ERROR } from "@/components/domain/activity/messages/fleetMessageStatus";
import { readReplyRecovering } from "@/components/domain/activity/messages/fleetMessageReaders";
import { messageOutcome, providerConnectionLost, PROVIDER_LOST_TITLE } from "@/components/domain/activity/messages/fleetFailureCopy";
import { readRunProgress } from "@/components/domain/activity/tools/presentation/run-progress";
import { useFleetLiveUpdates } from "@/components/domain/conversation/chrome/FleetLiveUpdates";
import { REPLY_ID_SUFFIX } from "@/components/domain/conversation/thread/useFleetThreadEntries";
import { OUTCOME, TURN_STATUS, failureSentenceFor } from "@/lib/turns/turn-summary";
import { OverflowLabel, panOverflowLabel } from "@/components/shared/OverflowLabel";
import { SummaryDisclosure } from "./SummaryDisclosure";

export const FailureInSummary = createContext<string | null>(null);

/** Attention belongs above the latest confirmed plan, even while the task list is loading. */
export function SummaryProgress({question, children}: {question: boolean; children?: ReactNode}) {
  const latest = useAuiState(state => state.thread.messages.at(-1));
  const reply = latest?.role === "assistant" ? latest : undefined;
  const connection = useFleetLiveUpdates(reply?.status.type === "running" && reply.metadata.custom.awaitingActivity === true);
  const progress = reply && readRunProgress(reply.content);
  const plan = progress?.plan;
  const current = progress?.currentStep;
  const completed = progress?.completedSteps ?? 0;
  const count = plan && `${completed} of ${plan.steps.length} ${plan.steps.length === 1 ? "step" : "steps"}`;
  const recovering = reply && readReplyRecovering(reply);
  const failure = reply?.metadata.custom?.status === STATUS_AGENT_ERROR && !recovering ? reply : null;
  const failureId = failure ? failure.id.endsWith(REPLY_ID_SUFFIX) ? failure.id.slice(0, -REPLY_ID_SUFFIX.length) : failure.id : null;
  const failureLabel = failure?.metadata.custom.failureLabel;
  const providerLost = failure && providerConnectionLost(failure);
  const reason = providerLost ? "Review the interrupted run" : typeof failureLabel === "string" && failureLabel ? failureSentenceFor(failureLabel) : "Review the failed request";
  const outcome = providerLost ? PROVIDER_LOST_TITLE : failure && messageOutcome(failure);
  const held = connection !== "live" || recovering || Boolean(failure);
  const stopped = reply?.metadata.custom.status === TURN_STATUS.CANCELLED;
  return <>
    {(question || connection === "paused" || failure) && <WorkSection title="Needs attention" tone={failure ? "failure" : connection === "paused" ? "attention" : undefined}>
      {question && <Button type="button" variant="outline" className="mb-lg w-full text-muted-foreground" onClick={event => {
        const viewport = event.currentTarget.closest(".fleet-thread-viewport");
        viewport?.querySelector("#fleet-approvals")?.scrollIntoView({block: "center"});
        viewport?.querySelector<HTMLTextAreaElement>("[data-conversation-footer] textarea")?.focus({preventScroll: true});
      }}><ChatCircleTextIcon size={16} />Review question</Button>}
      {failure && <SummaryDisclosure label={reason} tone="failure">
        {outcome && outcome !== reason && outcome !== OUTCOME.FAILED && <p>{outcome}</p>}
        <a className="text-label underline underline-offset-2" href={`#fleet-failure-${failureId}`}>Review in conversation</a></SummaryDisclosure>}
      {connection === "paused" && <Button type="button" variant="ghost" onClick={event => {
        const reconnect = event.currentTarget.closest(".fleet-thread-viewport")?.querySelector<HTMLButtonElement>("[data-connection-action]");
        reconnect?.focus();
      }}>Review connection</Button>}
    </WorkSection>}
    {plan && <WorkSection title="Plan">
      {held && <p className="text-eyebrow text-text-dim">Last confirmed progress</p>}
      <Button type="button" variant="ghost" aria-label={current ? `${current.step} ${count} · Show plan` : `Show plan ${count}`}
        onKeyDown={panOverflowLabel} className="summary-plan grid h-auto w-full justify-stretch gap-xs rounded-sm border-0 px-0 text-label leading-label font-semibold text-muted-foreground" onClick={event => {
          const plans = event.currentTarget.closest(".fleet-thread-viewport")?.querySelectorAll<HTMLDetailsElement>(".fleet-thread-log [data-run-plan]");
          const details = plans?.[plans.length - 1];
          if (details) { details.open = true; details.querySelector("summary")?.focus(); }
        }}>
        <span className="flex min-w-0 items-center justify-between gap-md">
          <OverflowLabel className="flex-1 text-left">{stopped ? "Run stopped" : current?.step ?? "Show plan"}</OverflowLabel>
          <span className="shrink-0 text-[var(--aurora)] tabular-nums">{count}</span>
        </span>
        <span aria-hidden="true" className="flex h-sm gap-1 overflow-hidden">
          {plan.steps.map((step, index) => <span key={index} data-plan-step={step.status} className={`min-w-0 flex-1 rounded-full ${step.status === "completed" ? "bg-[var(--aurora)]" : "bg-border-strong"}`} />)}
        </span>
        <progress className="sr-only" aria-label="Plan completion" value={completed} max={plan.steps.length} />
      </Button>
    </WorkSection>}
    <FailureInSummary value={failureId}>{children}</FailureInSummary>
  </>;
}
