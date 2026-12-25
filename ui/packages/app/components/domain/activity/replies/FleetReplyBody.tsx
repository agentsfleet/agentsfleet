"use client";

import { useContext } from "react";
import { QuestionEchoMessage } from "../../approvals/FleetQuestionPresentation";
import type { MessageState } from "@assistant-ui/react";
import { FLEET_OUTCOME_CLASS } from "../messages/FleetFailedOutcome";
import { FleetReplyFailure, lastFailedRunCall } from "./FleetReplyFailure";
import { FleetMessageRow, ROW_TONE } from "../messages/FleetMessageRow";
import { replyThinking } from "./fleet-reply-content";
import { turnToolStates } from "../tools/presentation/tool-call-activity";
import { readRunProgress } from "../tools/presentation/run-progress";
import { FleetReplyParts } from "./FleetReplyParts";
import { ReplyFiles } from "../../shared/chat/ReplyFiles";
import { FleetReplyActions } from "./FleetReplyActions";
import { useRestartAnnouncement, useSettleAnnouncement } from "./FleetReplyAnnouncements";
import { messageOutcome } from "../messages/fleetFailureCopy";
import { readOmittedCallCount, readOutcome, readQueued, readReasoningSpan, readReplyRecovering, readReplyWallMs, readRestartAttempt, readRunRestarted, readSubmittedAtMs } from "../messages/fleetMessageReaders";
import { AGENTSFLEET_TURN_STATUS } from "@/lib/streaming/fleet-stream-row";
import { STATUS_AGENT_ERROR } from "../messages/fleetMessageStatus";
import { STATUS_RUNNING } from "./fleetReplyMessage";
import { RetryHistory } from "../../conversation/thread/useRetryHistory";
import { REPLY_ID_SUFFIX } from "../../conversation/thread/useFleetThreadEntries";
import { useFirstVisiblePaint } from "./useFirstVisiblePaint";
import type { DurableTaskStatus } from "@/lib/api/tasks";
import { NativeDurableTaskPrBadge } from "../../tasks/NativeTaskPrBadge";
import { DurableTaskActivityTimeline } from "../../tasks/TaskActivityTimeline";
import { TASK_RUN_STATE_LABEL } from "../../tasks/TaskRunHeading";
import { TaskConversationCard } from "../../tasks/TaskConversationCard";
import { TaskRunBlock } from "../../tasks/TaskRunBlock";
import { TaskRunProgress, type TaskRunProgressData } from "../../tasks/TaskRunProgress";
import { useFleetDurableTaskDetails } from "../../tasks/FleetTaskProvider";
import { useFleetLiveUpdates } from "../../conversation/chrome/FleetLiveUpdates";
import { ContextProgressStatus } from "../../usage/ContextProgressStatus";
import { readContextProgress } from "@/lib/context-progress";

const RECOVERING_LABEL = "Loading final reply; retrying if needed…";
const DEFAULT_SENDER = "Fleet";

/**
 * The fleet's answer as assistant-ui message parts, in its own row beneath the
 * trigger that woke the fleet. Whether it is still running is the message's
 * status; what it contains is its parts.
 */
export function FleetReply({
  message,
  senderLabel,
  status,
}: {
  message: MessageState;
  senderLabel: string;
  status: string;
}) {
  const showQuestionInGate = useContext(QuestionEchoMessage) === message.id;
  const turnId = message.id.endsWith(REPLY_ID_SUFFIX) ? message.id.slice(0, -REPLY_ID_SUFFIX.length) : message.id;
  const previous = useContext(RetryHistory).get(turnId);
  const errored = status === STATUS_AGENT_ERROR && !previous;
  const running = message.status?.type === STATUS_RUNNING;
  const recovering = readReplyRecovering(message);
  const answer = running ? "" : message.content.flatMap(part => part.type === "text" ? [part.text] : []).join("\n\n").trim();
  const span = readReasoningSpan(message);
  const omittedCalls = readOmittedCallCount(message);
  const observed = message.metadata.custom.observedStart;
  const queued = observed === AGENTSFLEET_TURN_STATUS.QUEUED || (!observed && readQueued(message));
  const context = running && !recovering && !showQuestionInGate ? readContextProgress(message.metadata.custom.contextProgress) : undefined;
  const liveUpdates = useFleetLiveUpdates(message.metadata.custom.awaitingActivity === true, running);
  const held = running && liveUpdates !== "live";
  const pauseParts = held || recovering || showQuestionInGate || Boolean(context);
  const lastPart = message.content.at(-1);
  const sprite = !running || held || recovering || showQuestionInGate ? "still"
    : context ? context.state === "summarizing" ? "context" : "still" : queued ? "queue"
    : readRunProgress(message.content).activeIndices.length ? "active"
    : lastPart?.type === "text" && !replyThinking(message.content) ? "writing" : "still";
  useFirstVisiblePaint(turnId, readSubmittedAtMs(message), message.content.length > 0);
  const sender = senderLabel || DEFAULT_SENDER;
  const details = useFleetDurableTaskDetails();
  const taskId = typeof message.metadata.custom.durableTaskId === "string" ? message.metadata.custom.durableTaskId : null;
  const taskTitle = typeof message.metadata.custom.durableTaskTitle === "string" ? message.metadata.custom.durableTaskTitle : null;
  const taskResource = taskId ? details.get(taskId) : undefined;
  const customState = typeof message.metadata.custom.durableTaskState === "string" && Object.hasOwn(TASK_RUN_STATE_LABEL, message.metadata.custom.durableTaskState)
    ? (message.metadata.custom.durableTaskState as DurableTaskStatus) : undefined;
  const taskState = taskResource?.kind === "ready" ? taskResource.value.context.state : customState ?? taskResource?.previous?.context.state;
  const lastConfirmed = taskResource && taskResource.kind !== "ready" && !customState && Boolean(taskResource.previous);
  useRestartAnnouncement(readRunRestarted(message) ? readRestartAttempt(message) : undefined);
  const stopped = status === AGENTSFLEET_TURN_STATUS.CANCELLED;
  const taskStopped = stopped || errored || status === AGENTSFLEET_TURN_STATUS.GATE_BLOCKED || (customState ?? taskState) === "blocked";
  const failedCallId = errored ? lastFailedRunCall(message.content)?.toolCallId ?? null : taskId ? null : undefined;
  const taskProgress: TaskRunProgressData | undefined = taskId
    ? {content: message.content, activity: message.metadata.custom.durableTaskActivity, outcome: readOutcome(message), running: running && !held && !recovering, stopped: !running && taskStopped, state: customState}
    : undefined;
  const attention = stopped || status === AGENTSFLEET_TURN_STATUS.GATE_BLOCKED;
  const start = observed ?? (status === AGENTSFLEET_TURN_STATUS.OPTIMISTIC ? status : undefined);
  const outcome = previous === "succeeded" ? AGENTSFLEET_TURN_STATUS.PROCESSED : previous ? "retried" : status;
  // Spoken the way the row reads: who replied, then what they said.
  useSettleAnnouncement(!running && !recovering && !errored && !previous, sender, stopped || !answer ? messageOutcome(message) : answer);
  const body = <>
    {held && <p className="text-label text-text-dim">{liveUpdates === "paused" ? "Last confirmed activity" : "Live updates restored · Waiting for the next update"}</p>}
    {readRunRestarted(message) ? <p className="text-body-sm text-text-subtle">Run restarted</p> : null}
    <ReplyFiles turnId={turnId} files={running || recovering ? null : message.metadata.custom.artifacts}>
    <FleetReplyParts showQuestionInGate={showQuestionInGate} running={running} queued={queued} held={pauseParts} hideTaskStopText={taskProgress?.stopped} turnStatus={start} turnId={turnId}
      overrides={turnToolStates(message.content, outcome, running)}
      failedCallId={failedCallId}
      reasoning={reasoningText(message)} span={span} content={message.content}
      wallMs={readReplyWallMs(message)} />
    </ReplyFiles>
    {running && !held ? <ContextProgressStatus value={context} /> : null}
    {omittedCalls > 0 ? <p className="mb-xs text-body-sm text-text-subtle">{omittedCalls} more {omittedCalls === 1 ? "call" : "calls"} not recorded</p> : null}
    {errored && !running && !recovering && !taskProgress ? <FleetReplyFailure message={message} turnId={turnId} /> : null}
    {message.metadata.custom.sharedMemoryDenied === true && <p className="text-conversation text-attention">Shared memory access wasn’t granted.</p>}
    {previous ? <output className="font-sans text-mono leading-mono text-text-subtle">{previous === "succeeded"
      ? "Previous attempt stopped — retried and succeeded below" : "Previous attempt stopped — retried below"}</output> : null}
    {!previous && !taskProgress?.stopped && (stopped || answer.length === 0) && !running && !errored ? <p className={attention ? "text-conversation text-attention" : FLEET_OUTCOME_CLASS}>{messageOutcome(message)}</p> : null}
    {recovering ? <output data-chat-loading="true" aria-label={RECOVERING_LABEL} className="text-body-sm text-text-subtle">{RECOVERING_LABEL}</output> : null}
    {taskId && !taskTitle && taskProgress && <TaskConversationCard taskId={taskId} progress={taskProgress}>
      <TaskRunProgress data={taskProgress} state={taskState} />
    </TaskConversationCard>}
    <NativeDurableTaskPrBadge showTask={!taskId} activity={message.metadata.custom.durableTaskActivity} />
    {!taskProgress && <DurableTaskActivityTimeline value={message.metadata.custom.durableTaskActivity} />}
    <FleetReplyActions answer={answer} settled={!running && !errored && !recovering && !previous} />
  </>;
  return (
    <FleetMessageRow
      sender={sender}
      createdAt={message.createdAt}
      tone={ROW_TONE.FLEET}
      messageRole="assistant"
      failed={errored}
      motion={sprite}
    >
      {taskId && taskTitle ? <TaskRunBlock durableTaskId={taskId} title={taskTitle} state={taskProgress?.stopped ? "blocked" : taskState} lastConfirmed={lastConfirmed} progress={taskProgress}>{body}</TaskRunBlock> : body}
    </FleetMessageRow>
  );
}

function reasoningText(message: MessageState): string {
  for (const part of message.content) {
    if (part.type === "reasoning") return part.text;
  }
  return "";
}
