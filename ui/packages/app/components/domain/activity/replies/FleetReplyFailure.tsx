"use client";

import { memo, useMemo } from "react";
import { useAui, useAuiState, type MessageState } from "@assistant-ui/react";
import { useCurrentUser } from "@/lib/auth/client";
import { RETRIED_REQUEST } from "@/lib/chat-message-text";
import { isSteerBy, parsePayload } from "@/lib/turns/turn-summary";
import { ChatFailure } from "../../shared/chat/ChatFailure";
import { messageOutcome } from "../messages/fleetFailureCopy";
import { readFailureDetail, readFailureLabel, readRequestJson } from "../messages/fleetMessageReaders";

/** Retry is a new user request through the same delivery queue as the composer. */
export const FleetReplyFailure = memo(function FleetReplyFailure({message}: {message: MessageState}) {
  const aui = useAui();
  const running = useAuiState(state => state.thread.isRunning);
  const disabled = useAuiState(state => state.thread.isDisabled);
  const {userId} = useCurrentUser();
  const actor = message.metadata.custom.requestActor;
  const json = readRequestJson(message);
  const request = useMemo(() => retryText(actor, json, userId), [actor, json, userId]);
  const retry = useMemo(() => request ? () => aui.thread().append({
    content: [{type: "text", text: request}], metadata: {custom: {[RETRIED_REQUEST]: message.id}},
  }) : undefined, [aui, request, message.id]);
  const reason = readFailureLabel(message);
  const detail = readFailureDetail(message);
  const outcome = messageOutcome(message);
  const description = outcome && outcome !== "The run failed."
    ? outcome : "Your fleet couldn’t complete this request. You can try again.";
  return <ChatFailure title="Couldn’t complete this request" description={description}
    onRetry={disabled ? undefined : retry} disabled={running}
    details={<>{reason ? <p>Reason: {reason}</p> : null}{detail ? <p>{detail}</p> : null}
      {!reason && !detail ? <p>No further details were reported.</p> : null}</>} />;
});

function retryText(actor: unknown, json: string | null, userId: string | null | undefined): string | undefined {
  if (typeof actor !== "string" || !isSteerBy(actor, userId ?? null)) return undefined;
  const text = parsePayload(json)?.message;
  return typeof text === "string" && text.trim() ? text : undefined;
}
