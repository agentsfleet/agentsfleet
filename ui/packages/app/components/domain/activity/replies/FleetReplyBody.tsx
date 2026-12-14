"use client";

import { useContext } from "react";
import { QuestionEchoMessage } from "../../approvals/FleetQuestionPresentation";
import type { MessageState } from "@assistant-ui/react";
import { FLEET_OUTCOME_CLASS } from "../messages/FleetFailedOutcome";
import { FleetReplyFailure } from "./FleetReplyFailure";
import { FleetMessageRow, ROW_TONE } from "../messages/FleetMessageRow";
import { FleetReplyParts } from "./FleetReplyParts";
import { FleetReplyActions } from "./FleetReplyActions";
import { useRestartAnnouncement, useSettleAnnouncement } from "./FleetReplyAnnouncements";
import { messageOutcome } from "../messages/fleetFailureCopy";
import { readOmittedCallCount, readQueued, readReasoningSpan, readReplyRecovering, readReplyWallMs, readRestartAttempt, readRunRestarted, readSubmittedAtMs } from "../messages/fleetMessageReaders";
import { STATUS_AGENT_ERROR } from "../messages/fleetMessageStatus";
import { STATUS_RUNNING } from "./fleetReplyMessage";
import { REPLY_ID_SUFFIX } from "../../conversation/thread/useFleetThreadEntries";
import { useFirstVisiblePaint } from "./useFirstVisiblePaint";
import type { DurableTaskStatus } from "@/lib/api/tasks";
import { NativeDurableTaskPrBadge } from "../../tasks/NativeTaskPrBadge";
import { DurableTaskActivityTimeline } from "../../tasks/TaskActivityTimeline";
import { TASK_RUN_STATE_LABEL } from "../../tasks/TaskRunHeading";
import { TaskConversationCard } from "../../tasks/TaskConversationCard";
import { TaskRunBlock } from "../../tasks/TaskRunBlock";
import { useFleetDurableTaskDetails } from "../../tasks/FleetTaskProvider";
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
  const errored = status === STATUS_AGENT_ERROR;
  const running = message.status?.type === STATUS_RUNNING;
  const recovering = readReplyRecovering(message);
  const answer = message.content.flatMap(part => part.type === "text" ? [part.text] : []).join("\n\n").trim();
  const span = readReasoningSpan(message);
  const omittedCalls = readOmittedCallCount(message);
  const queued = readQueued(message);
  const context = readContextProgress(message.metadata.custom.contextProgress);
  const turnId = message.id.endsWith(REPLY_ID_SUFFIX) ? message.id.slice(0, -REPLY_ID_SUFFIX.length) : message.id;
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
  // Spoken the way the row reads: who replied, then what they said.
  useSettleAnnouncement(!running && !recovering, sender, answer.length > 0 ? answer : messageOutcome(message));
  const body = <>
    {readRunRestarted(message) ? <p className="text-body-sm text-text-subtle">Run restarted</p> : null}
    <FleetReplyParts showQuestionInGate={showQuestionInGate} running={running} queued={queued} turnId={turnId}
      reasoning={reasoningText(message)} span={span} content={message.content}
      wallMs={readReplyWallMs(message)} contextProgress={context} plainText={message.metadata.custom.previewUpload === true} />
    {running ? <ContextProgressStatus value={context} /> : null}
    {omittedCalls > 0 ? <p className="mb-xs text-body-sm text-text-subtle">{omittedCalls} more {omittedCalls === 1 ? "call" : "calls"} not recorded</p> : null}
    {errored && !running && !recovering ? <div id={`fleet-failure-${turnId}`} tabIndex={-1} className="rounded-chip focus-visible:outline-2 focus-visible:outline-ring"><FleetReplyFailure message={message} /></div> : null}
    {answer.length === 0 && !running && !errored ? <p className={FLEET_OUTCOME_CLASS}>{messageOutcome(message)}</p> : null}
    {recovering ? <output data-chat-loading="true" aria-label={RECOVERING_LABEL} className="text-body-sm text-text-subtle">{RECOVERING_LABEL}</output> : null}
    {taskId && !taskTitle && <TaskConversationCard taskId={taskId} />}
    <NativeDurableTaskPrBadge showTask={!taskId} activity={message.metadata.custom.durableTaskActivity} />
    <DurableTaskActivityTimeline value={message.metadata.custom.durableTaskActivity} running={running} />
    <FleetReplyActions answer={answer} settled={!running && !errored && !recovering} />
  </>;
  return (
    <FleetMessageRow
      sender={sender}
      createdAt={message.createdAt}
      tone={ROW_TONE.FLEET}
      messageRole="assistant"
      failed={errored}
      annotation={running && !recovering && !context && message.content.at(-1)?.type === "text"
        ? <span data-chat-loading="true" className="shrink-0 text-eyebrow">Writing…</span> : null}
    >
      {taskId && taskTitle ? <TaskRunBlock durableTaskId={taskId} title={taskTitle} state={taskState} lastConfirmed={lastConfirmed}>{body}</TaskRunBlock> : body}
    </FleetMessageRow>
  );
}

function reasoningText(message: MessageState): string {
  for (const part of message.content) {
    if (part.type === "reasoning") return part.text;
  }
  return "";
}
