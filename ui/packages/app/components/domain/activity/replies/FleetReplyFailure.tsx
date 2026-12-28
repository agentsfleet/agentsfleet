"use client";

import { memo, useMemo } from "react";
import { useAui, useAuiState, type MessageState } from "@assistant-ui/react";
import { useCurrentUser } from "@/lib/auth/client";
import { RETRIED_REQUEST, RETRIED_UPLOADS } from "@/lib/chat-message-text";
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
  const savedUploads = useMemo(() => readUploads(message), [message]);
  const savedUploadIds = useMemo(() => {
    if (savedUploads.length > 0) return savedUploads.map(upload => upload.id);
    if (!Array.isArray(payload?.uploads)) return [];
    return payload.uploads.filter((id): id is string => typeof id === "string" && id.trim().length > 0);
  }, [savedUploads, payload]);
  const text = payload?.message;
  const hasText = typeof text === "string" && text.trim().length > 0;
  const requestText = typeof text === "string" ? text : "";
  const canRetry = ownRequest && !disabled && (hasText || savedUploadIds.length > 0);
  const retry = useMemo(() => canRetry ? () => aui.thread().append({
    content: [{type: "text", text: requestText}],
    metadata: {custom: {
      [RETRIED_REQUEST]: {turnId, replyToFleetId: payload?.reply_to_fleet_id},
      ...(savedUploadIds.length > 0 ? {[RETRIED_UPLOADS]: {ids: savedUploadIds, uploads: savedUploads}} : {}),
    }},
  }) : undefined, [aui, canRetry, payload, requestText, savedUploadIds, savedUploads, turnId]);
  const reason = readFailureLabel(message);
  const detail = readFailureDetail(message);
  const outcome = messageOutcome(message);
  const failure = outcome && outcome !== "The run failed." ? outcome : "Your fleet couldn’t complete this request.";
  const lastCall = message.content.findLast(part => part.type === "tool-call");
  const lastStatus = readToolResult(lastCall?.result)?.status;
  const failedCall = lastFailedRunCall(message.content);
  const context = failedCall ? toolActivity(failedCall.toolName, failedCall.args, CELL_STATE.FAILED)
    : lastCall && lastStatus === CELL_STATE.INTERRUPTED ? toolActivity(lastCall.toolName, lastCall.args, lastStatus) : undefined;
  const providerLost = providerConnectionLost(message);
  const recovery = retry ? "Your message is saved. Retrying starts a new run."
    : disabled || ownRequest ? "The run ended before the reply was complete." : "Send a new message to continue.";
  const guidance = retry ? "Resend the original request to try again." : undefined;
  const operation = context && [context.label, context.target].filter(Boolean).join(" · ");
  const diagnostic = !providerLost && context && reason && detail === failure ? null : detail;
  const recoveryContext = providerLost ? {guidance: operation ? recovery : undefined} : context && {guidance};
  return <div id={`fleet-failure-${turnId}`} tabIndex={-1} className={context || providerLost ? "fleet-failure-context" : "rounded-chip"}>
    <ChatFailure title={providerLost ? PROVIDER_LOST_TITLE : context ? failure : "Couldn’t complete this request"}
      description={operation || (providerLost ? recovery : failure)}
      context={recoveryContext} onRetry={retry} disabled={running}
      details={<>{reason ? <p>Reason: {reason}</p> : null}{diagnostic ? <p>{diagnostic}</p> : null}
        {!reason && !diagnostic ? <p>No further details were reported.</p> : null}</>} />
  </div>;
});
