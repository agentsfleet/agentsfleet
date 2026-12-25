import type { ToolOverrides } from "../tools/presentation/tool-call-activity";
import type { MessageState } from "@assistant-ui/react";
import type { readReasoningSpan } from "../messages/fleetMessageReaders";
import { AGENTSFLEET_TURN_STATUS } from "@/lib/streaming/fleet-stream-row";
import { z } from "zod";

export type ReplyContext = {
  running: boolean; queued: boolean; turnId: string; reasoning: string;
  span: ReturnType<typeof readReasoningSpan>;
  content: MessageState["content"];
  wallMs?: number | null;
  turnStatus?: unknown;
  overrides?: ToolOverrides;
  failedCallId?: string | null;
  held?: boolean;
  hideTaskStopText?: boolean;
};
export type DefaultReplyContent = {text: string | null; label: string; href: string | null};

const displayFieldsSchema = z.object({
  text: z.string().optional().catch(undefined), title: z.string().optional().catch(undefined),
  filename: z.string().optional().catch(undefined), url: z.url({protocol: /^https?$/}).optional().catch(undefined),
});

/** Arbitrary data, binary bodies and component specs are never rendered as HTML. */
export function readDefaultReplyContent(part: unknown): DefaultReplyContent {
  const result = displayFieldsSchema.safeParse(part);
  const fields = result.success ? result.data : {};
  return {text: fields.text?.trim() || null,
    label: fields.title?.trim() || fields.filename?.trim() || "Activity details", href: fields.url ?? null};
}

export const RUN_STARTED = "Working";

/** Reasoning stays first even when a later span resumes after partial prose. */
export function replyThinking(content: MessageState["content"]) {
  const first = content.at(0);
  return first?.type === "reasoning" && first.status?.type === "running";
}

/** Only an observed admission or start has a precise transitional label. */
export function startActivity(status: unknown) {
  if (status === AGENTSFLEET_TURN_STATUS.OPTIMISTIC) return "Sending…";
  if (status === AGENTSFLEET_TURN_STATUS.QUEUED) return "Queued";
  if (status === AGENTSFLEET_TURN_STATUS.RECEIVED) return RUN_STARTED;
}
