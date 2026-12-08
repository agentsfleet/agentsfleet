import type { ReactNode } from "react";
import type { DefaultReplyContent as DefaultContent, ReplyContext } from "./fleet-reply-content";
import { MessagePrimitive, MessagePartPrimitive, groupPartByType } from "@assistant-ui/react";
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
import { readDefaultReplyContent } from "./fleet-reply-content";
import { STATUS_RUNNING } from "./fleetReplyMessage";

const GROUP = {REASONING: "group-reasoning", TOOL: "group-tool"} as const;
const REPLY_GROUP_BY = groupPartByType({reasoning: [GROUP.REASONING], "tool-call": [GROUP.TOOL]});
type ReplyRenderInfo = MessagePrimitive.GroupedParts.RenderInfo<(typeof GROUP)[keyof typeof GROUP]>;

export function FleetReplyParts({showQuestionInGate, ...reply}: ReplyContext & {showQuestionInGate?: boolean}) {
  const progress = readRunProgress(reply.content);
  return <MessagePrimitive.GroupedParts groupBy={REPLY_GROUP_BY}>{info => showQuestionInGate && info.part.type === "text" ? null : renderReplyPart(info, reply, progress)}</MessagePrimitive.GroupedParts>;
}

/** The native pipeline resolves registered tool UI and owns part identity. */
export function renderReplyPart({part, children}: ReplyRenderInfo, reply: ReplyContext, progress?: ReturnType<typeof readRunProgress>): ReactNode {
  switch (part.type) {
    case GROUP.REASONING: return <FleetThought live={part.status.type === STATUS_RUNNING} reasoning={reply.reasoning}
      startedAtMs={reply.span.startedAtMs} endedAtMs={reply.span.endedAtMs}>{children}</FleetThought>;
    case GROUP.TOOL: return <>{progress && <FleetRunProgress turnId={reply.turnId} progress={progress} indices={part.indices} running={reply.running} />}
      <FleetToolGroup content={reply.content} indices={part.indices}
      running={reply.running} wallMs={reply.wallMs} turnId={reply.turnId}>{children}</FleetToolGroup></>;
    case "reasoning": return <p className="whitespace-pre-wrap text-body-sm leading-prose text-text-dim">{part.text}</p>;
    case "tool-call": return part.toolUI ?? <FleetRegisteredTool {...part} />;
    case "text": return <ReplyText streaming={reply.running} plainText={reply.plainText} />;
    case "indicator": return reply.contextProgress || reply.content.some(item => item.type === "tool-call" && item.result === undefined)
      ? null : <ChatReplyProgress label={reply.queued ? QUEUED_PROGRESS_LABEL : "Working"} />;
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

/** Keep deferred Markdown parsing mounted through streaming and completion. */
function ReplyText({streaming, plainText}: {streaming: boolean; plainText?: boolean}) {
  return <>{plainText ? <p className="whitespace-pre-wrap leading-conversation"><MessagePartPrimitive.Text /></p> : <FleetReplyMarkdown />}
    {streaming ? <span className="sr-only" aria-label="streaming">Receiving reply</span> : null}</>;
}
