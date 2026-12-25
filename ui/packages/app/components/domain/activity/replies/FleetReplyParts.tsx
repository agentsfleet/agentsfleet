import type { ReactNode } from "react";
import type { DefaultReplyContent as DefaultContent, ReplyContext } from "./fleet-reply-content";
import { MessagePrimitive, groupPartByType } from "@assistant-ui/react";
import { FleetMarkdown, FleetReplyMarkdown } from "../../shared/chat/FleetMarkdown";
import { ChatReplyProgress } from "@/components/domain/shared/chat/ChatReplyProgress";
import { QUEUED_PROGRESS_LABEL } from "@/components/domain/shared/chat/ChatProgressLabel";
import { ACTIVITY_TRACE_PART } from "./fleet-activity-trace";
import { FleetActivityTrace } from "./FleetActivityTrace";
import { FleetThought } from "./FleetThought";
import { FleetToolGroup } from "../tools/FleetToolGroup";
import { readRunProgress } from "../tools/presentation/run-progress";
import { FleetRunProgress } from "../tools/FleetRunProgress";
import { FleetRegisteredTool } from "../tools/FleetToolRegistry";
import { readDefaultReplyContent, startActivity } from "./fleet-reply-content";
import { taskStopReason } from "../../tasks/TaskRunProgress";
import { STATUS_RUNNING } from "./fleetReplyMessage";

const GROUP = {REASONING: "group-reasoning", TOOL: "group-tool"} as const;
const REPLY_GROUP_BY = groupPartByType({reasoning: [GROUP.REASONING], "tool-call": [GROUP.TOOL]});
type ReplyRenderInfo = MessagePrimitive.GroupedParts.RenderInfo<(typeof GROUP)[keyof typeof GROUP]>;

export function FleetReplyParts({showQuestionInGate, ...reply}: ReplyContext & {showQuestionInGate?: boolean}) {
  const progress = readRunProgress(reply.content);
  return <MessagePrimitive.GroupedParts groupBy={REPLY_GROUP_BY}>{info => showQuestionInGate && info.part.type === "text" ? null : renderReplyPart(info, reply, progress)}</MessagePrimitive.GroupedParts>;
}

/** The native pipeline resolves registered tool UI and owns part identity. */
export function renderReplyPart({part, children}: ReplyRenderInfo, reply: ReplyContext, progress = readRunProgress(reply.content)): ReactNode {
  switch (part.type) {
    case GROUP.REASONING: return <FleetThought live={!reply.held && part.status.type === STATUS_RUNNING} reasoning={reply.reasoning}
      startedAtMs={reply.span.startedAtMs} endedAtMs={reply.span.endedAtMs}>{children}</FleetThought>;
    case GROUP.TOOL: return <><FleetRunProgress turnId={reply.turnId} progress={progress} indices={part.indices} running={reply.running && !reply.held} />
      <FleetToolGroup content={reply.content} indices={part.indices} failedCallId={reply.failedCallId} overrides={reply.overrides}
      running={reply.running} paused={reply.held} step={progress.currentStep?.step} wallMs={reply.wallMs} turnId={reply.turnId}>{children}</FleetToolGroup></>;
    case "reasoning": return <div className="text-text-dim"><FleetMarkdown external expandable preserveBreaks>{part.text}</FleetMarkdown></div>;
    case "tool-call": return part.toolUI ?? <FleetRegisteredTool {...part} />;
    case "text": {
      const streaming = reply.running && !reply.held;
      if (reply.hideTaskStopText && taskStopReason(part.text)) return null;
      return <>
        <FleetReplyMarkdown text={part.text} turnId={reply.turnId} running={reply.running} streaming={streaming} />
        {streaming ? <span className="sr-only" data-chat-loading="true" aria-label="streaming">Writing…</span> : null}
      </>;
    }
    case "indicator": {
      if (reply.held || reply.content.length > 0) return null;
      const label = reply.queued ? QUEUED_PROGRESS_LABEL : "Working";
      const activity = startActivity(reply.turnStatus);
      return <ChatReplyProgress label={label} activity={activity} />;
    }
    case "data": return part.name === ACTIVITY_TRACE_PART ? <FleetActivityTrace data={part.data} /> : <DefaultReplyContent data={readDefaultReplyContent(part)} />;
    default: return <DefaultReplyContent data={readDefaultReplyContent(part)} />;
  }
}

function DefaultReplyContent({data}: {data: DefaultContent}) {
  return <div className="space-y-sm text-label">
    {data.text ? <FleetMarkdown expandable>{data.text}</FleetMarkdown> : data.href ? null
      : <p className="text-muted-foreground">{data.label} · Preview unavailable.</p>}
    {data.href ? <a href={data.href} target="_blank" rel="noreferrer noopener"
      className="break-words underline decoration-border-strong underline-offset-2 hover:decoration-foreground">{data.label}</a> : null}
  </div>;
}
