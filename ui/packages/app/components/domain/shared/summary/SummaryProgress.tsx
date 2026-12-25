"use client";

import { createContext, type ReactNode } from "react";
import { useAuiState } from "@assistant-ui/react";
import { Button } from "@agentsfleet/design-system";
import { ChatCircleTextIcon } from "@phosphor-icons/react/ssr";
import { usePendingFleetRequest } from "@/components/domain/approvals/FleetQuestionPresentation";
import { useFleetDurableTaskView } from "@/components/domain/tasks/FleetTaskProvider";
import { WorkSection } from "./WorkSection";
import { toolGroupActivity } from "@/components/domain/activity/tools/presentation/tool-call-activity";
import { RunStartLabel } from "../chat/ChatReplyProgress";
import { THOUGHT_LIVE_LABEL } from "@/components/domain/activity/replies/FleetThought";
import { CONTEXT_LABEL } from "@/components/domain/usage/ContextProgressStatus";
import { STATUS_AGENT_ERROR } from "@/components/domain/activity/messages/fleetMessageStatus";
import { readReplyRecovering } from "@/components/domain/activity/messages/fleetMessageReaders";
import { messageOutcome, providerConnectionLost, PROVIDER_LOST_TITLE } from "@/components/domain/activity/messages/fleetFailureCopy";
import { readRunProgress } from "@/components/domain/activity/tools/presentation/run-progress";
import { useFleetLiveUpdates } from "@/components/domain/conversation/chrome/FleetLiveUpdates";
import { REPLY_ID_SUFFIX } from "@/components/domain/conversation/thread/useFleetThreadEntries";
import { replyThinking, startActivity } from "@/components/domain/activity/replies/fleet-reply-content";
import { readContextProgress } from "@/lib/context-progress";
import { OUTCOME, TURN_STATUS, failureSentenceFor } from "@/lib/turns/turn-summary";
import { SummaryDisclosure } from "./SummaryDisclosure";

export const FailureInSummary = createContext<string | null>(null);

/** Attention belongs above the latest confirmed plan, even while the task list is loading. */
export function SummaryProgress({question, children}: {question: boolean; children?: ReactNode}) {
  const latest = useAuiState(state => state.thread.messages.at(-1));
  const pendingApprovals = useFleetDurableTaskView()?.approvals?.count ?? 0;
  const pendingRequest = usePendingFleetRequest(pendingApprovals);
  const reply = latest?.role === "assistant" ? latest : undefined;
  const connection = useFleetLiveUpdates(reply?.status.type === "running" && reply.metadata.custom.awaitingActivity === true);
  const progress = reply && readRunProgress(reply.content);
  const plan = progress?.plan;
  const current = progress?.currentStep;
  const completed = progress?.completedSteps ?? 0;
  const count = plan && `${completed} of ${plan.steps.length} steps`;
  const recovering = reply && readReplyRecovering(reply);
  const running = reply?.status.type === "running" && !recovering;
  const context = running && !question && readContextProgress(reply.metadata.custom.contextProgress);
  const active = running && !context && progress?.activeIndices.length
    ? toolGroupActivity(reply.content, progress.activeIndices, true) : undefined;
  const failure = reply?.metadata.custom?.status === STATUS_AGENT_ERROR && !recovering ? reply : null;
  const failureId = failure ? failure.id.endsWith(REPLY_ID_SUFFIX) ? failure.id.slice(0, -REPLY_ID_SUFFIX.length) : failure.id : null;
  const failureLabel = failure?.metadata.custom.failureLabel;
  const providerLost = failure && providerConnectionLost(failure);
  const reason = providerLost ? "Review the interrupted run" : typeof failureLabel === "string" && failureLabel ? failureSentenceFor(failureLabel) : "Review the failed request";
  const outcome = providerLost ? PROVIDER_LOST_TITLE : failure && messageOutcome(failure);
  const held = connection !== "live" || recovering || Boolean(failure);
  const last = running ? reply.content.at(-1) : undefined;
  const start = running && !last ? startActivity(reply.metadata.custom.observedStart ?? reply.metadata.custom.status) : undefined;
  const thinking = running && replyThinking(reply.content);
  const activity = context ? CONTEXT_LABEL[context.state] : active?.label ??
    (thinking ? THOUGHT_LIVE_LABEL : last?.type === "text" ? "Writing reply" : start);
  const stopped = reply?.metadata.custom.status === TURN_STATUS.CANCELLED;
  const result = !question && !pendingRequest && !stopped && !held && !running && (plan ? completed === plan.steps.length :
    reply?.metadata.custom.status === TURN_STATUS.PROCESSED && reply.content.some(part => part.type === "text" && part.text.trim()));
  return <>
    {(question || connection === "paused" || failure) && <WorkSection title="Needs attention" attention={connection === "paused"} failed={Boolean(failure)}>
      {question && <Button type="button" variant="outline" className="mb-lg w-full text-muted-foreground" onClick={event => {
        const viewport = event.currentTarget.closest(".fleet-thread-viewport");
        viewport?.querySelector("#fleet-approvals")?.scrollIntoView({block: "center"});
        viewport?.querySelector<HTMLTextAreaElement>("[data-conversation-footer] textarea")?.focus({preventScroll: true});
      }}><ChatCircleTextIcon size={16} />Review question</Button>}
      {failure && <SummaryDisclosure label={reason}>
        {outcome && outcome !== reason && outcome !== OUTCOME.FAILED && <p>{outcome}</p>}
        <a className="text-label underline underline-offset-2" href={`#fleet-failure-${failureId}`}>Review in conversation</a></SummaryDisclosure>}
      {connection === "paused" && <Button type="button" variant="ghost" onClick={event => {
        const reconnect = event.currentTarget.closest(".fleet-thread-viewport")?.querySelector<HTMLButtonElement>("[data-connection-action]");
        reconnect?.focus();
      }}>Review connection</Button>}
    </WorkSection>}
    {(plan || activity || result || stopped) && <WorkSection title={result ? "Result" : "Progress"} hideTitle={Boolean(plan && !result)}>
      {held && <p className="text-eyebrow text-text-dim">Last confirmed progress</p>}
      {!plan && <div className="text-label">{stopped ? "Run stopped" : result ? "Reply ready for review" : activity && <RunStartLabel activity={activity} held={held} />}{active?.target && <small className="fleet-live-target">{active.target}</small>}</div>}
      {plan && <Button type="button" variant="ghost" aria-label={current ? `${current.step} ${count} · Show plan` : `Show plan ${count}`}
        className="summary-plan grid h-auto w-full justify-stretch gap-xs rounded-sm border-0 px-0 text-label leading-label font-semibold text-muted-foreground" onClick={event => {
          const plans = event.currentTarget.closest(".fleet-thread-viewport")?.querySelectorAll<HTMLDetailsElement>(".fleet-thread-log [data-run-plan]");
          const details = plans?.[plans.length - 1];
          if (details) { details.open = true; details.querySelector("summary")?.focus(); }
        }}>
        <span className="flex items-baseline justify-between gap-md">
          <span className="min-w-0 truncate text-left">{stopped ? "Run stopped" : current?.step ?? "Show plan"}</span>
          <span className="shrink-0 text-[var(--aurora)] tabular-nums">{count}</span>
        </span>
        <span aria-hidden="true" className="flex h-sm gap-1 overflow-hidden">
          {plan.steps.map((step, index) => <span key={index} data-plan-step={step.status} className={`min-w-0 flex-1 rounded-full ${step.status === "completed" ? "bg-[var(--aurora)]" : "bg-border-strong"}`} />)}
        </span>
        <progress className="sr-only" aria-label="Plan completion" value={completed} max={plan.steps.length} />
      </Button>}
    </WorkSection>}
    <FailureInSummary value={failureId}>{children}</FailureInSummary>
  </>;
}
