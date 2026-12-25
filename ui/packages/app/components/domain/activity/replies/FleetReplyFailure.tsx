"use client";

import { memo, useMemo } from "react";
import { useAui, useAuiState, type MessageState } from "@assistant-ui/react";
import { useCurrentUser } from "@/lib/auth/client";
import { RETRIED_REQUEST } from "@/lib/chat-message-text";
import { isSteerBy, parsePayload } from "@/lib/turns/turn-summary";
import { ChatFailure } from "../../shared/chat/ChatFailure";
import { recordedToolState, toolActivity } from "../tools/presentation/tool-call-activity";
import { CELL_STATE } from "../tools/copy/tool-call-copy";
import { readToolResult } from "./fleetReplyMessage";
import { messageOutcome, providerConnectionLost, PROVIDER_LOST_TITLE } from "../messages/fleetFailureCopy";
import { readFailureDetail, readFailureLabel, readRequestJson, readUploads } from "../messages/fleetMessageReaders";

export function lastFailedRunCall(content: MessageState["content"]) {
  const call = content.findLast(part => part.type === "tool-call");
  return call && recordedToolState(call.toolName, readToolResult(call.result), false) === CELL_STATE.FAILED ? call : undefined;
}

const ATTACH_FILES = "To retry, attach the original files again and send a new message.";

/** Retry is a new user request through the same delivery queue as the composer. */
export const FleetReplyFailure = memo(function FleetReplyFailure({message, turnId}: {message: MessageState; turnId: string}) {
  const aui = useAui();
  const running = useAuiState(state => state.thread.isRunning);
  const disabled = useAuiState(state => state.thread.isDisabled);
  const {userId} = useCurrentUser();
  const actor = message.metadata.custom.requestActor;
  const json = readRequestJson(message);
  const payload = useMemo(() => parsePayload(json), [json]);
  const ownRequest = typeof actor === "string" && isSteerBy(actor, userId ?? null);
  // Saved upload IDs describe the files but cannot supply the original bytes.
  const needsFiles = ownRequest && !disabled && (readUploads(message).length > 0 ||
    (Array.isArray(payload?.uploads) && payload.uploads.length > 0));
  const text = payload?.message;
  const request = ownRequest && !needsFiles && typeof text === "string" && text.trim() ? text : undefined;
  const retry = useMemo(() => request ? () => aui.thread().append({
    content: [{type: "text", text: request}], metadata: {custom: {[RETRIED_REQUEST]: turnId}},
  }) : undefined, [aui, request, turnId]);
  const reason = readFailureLabel(message);
  const detail = readFailureDetail(message);
  const outcome = messageOutcome(message);
  const failure = outcome && outcome !== "The run failed." ? outcome : "Your fleet couldn’t complete this request.";
  const description = needsFiles ? `${failure} ${ATTACH_FILES}` : failure;
  const lastCall = message.content.findLast(part => part.type === "tool-call");
  const lastStatus = readToolResult(lastCall?.result)?.status;
  const failedCall = lastFailedRunCall(message.content);
  const context = failedCall ? toolActivity(failedCall.toolName, failedCall.args, CELL_STATE.FAILED)
    : lastCall && lastStatus === CELL_STATE.INTERRUPTED ? toolActivity(lastCall.toolName, lastCall.args, lastStatus) : undefined;
  const action = disabled ? undefined : retry;
  const providerLost = providerConnectionLost(message);
  const recovery = needsFiles ? ATTACH_FILES : action ? "Your message is saved. Retrying starts a new run."
    : disabled || ownRequest ? "The run ended before the reply was complete." : "Send a new message to continue.";
  const guidance = needsFiles ? ATTACH_FILES : action ? "Resend the original request to try again." : undefined;
  const operation = context && [context.label, context.target].filter(Boolean).join(" · ");
  const diagnostic = !providerLost && context && reason && detail === failure ? null : detail;
  const recoveryContext = providerLost ? {guidance: operation ? recovery : undefined} : context && {guidance};
  return <div id={`fleet-failure-${turnId}`} tabIndex={-1} className={context || providerLost ? "fleet-failure-context" : "rounded-chip"}>
    <ChatFailure title={providerLost ? PROVIDER_LOST_TITLE : context ? failure : "Couldn’t complete this request"}
      description={operation || (providerLost ? recovery : description)}
      context={recoveryContext} onRetry={action} disabled={running}
      details={<>{reason ? <p>Reason: {reason}</p> : null}{diagnostic ? <p>{diagnostic}</p> : null}
        {!reason && !diagnostic ? <p>No further details were reported.</p> : null}</>} />
  </div>;
});
