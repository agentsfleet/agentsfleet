"use client";

import { memo, useMemo, useState, type ReactNode } from "react";
import { MessagePrimitive, useAuiState, type AssistantState } from "@assistant-ui/react";
import { fleetChatElements } from "../../conversation/thread/fleet-chat-adapters";
import { FleetChatElementView } from "./FleetChatElements";
import { ConversationDate } from "../../shared/identity/FleetTimestamp";

type MessageState = AssistantState["message"];

export function renderFleetMessage({message}: {message: MessageState}): ReactNode {
  return <FleetMessageRoot message={message} />;
}

const FleetMessageRoot = memo(function FleetMessageRoot({message}: {message: MessageState}) {
  const previous = useAuiState(state => state.thread.messages.at(message.index - 1)?.createdAt);
  const settled = message.role === "assistant" && message.status.type !== "running";
  // Only completed history may skip layout. Enabling containment on the
  // transition from live to complete would move the reader's scroll anchor.
  const [skipLayout] = useState(settled);
  const elements = useMemo(() => fleetChatElements(message), [message]);
  return <MessagePrimitive.Root className="w-full" data-testid="fleet-message"
    data-settled={settled ? "true" : undefined} data-skip-layout={skipLayout ? "true" : undefined}>
    <ConversationDate createdAt={message.createdAt} previous={message.index === 0 ? undefined : previous} />
    {elements.map(element => <FleetChatElementView key={element.kind} element={element} />)}
  </MessagePrimitive.Root>;
}, (prev, next) => {
  // The runtime can re-wrap a settled message as its neighbour streams.
  // Compare the fields used by the row and its adapters, including edits and backfill.
  const a = prev.message, b = next.message;
  return a.id === b.id && a.index === b.index && a.role === b.role && a.content === b.content &&
    a.createdAt === b.createdAt && a.metadata === b.metadata && a.status === b.status && a.attachments === b.attachments;
});
