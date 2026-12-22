"use client";

import { useLayoutEffect, useRef, useState, type MouseEvent } from "react";
import { MessageNotSentError, ThreadPrimitive, useAuiState, type AppendMessage } from "@assistant-ui/react";
import { Alert, Button } from "@agentsfleet/design-system";
import { FleetMarkdown } from "../shared/chat/FleetMarkdown";
import { APPROVAL_DECISION, APPROVAL_STATUS } from "@/lib/api/approvals-types";
import { fleetMessageText } from "@/lib/chat-message-text";
import { useApprovalDecision } from "./use-approval-decision";
import type { SummaryApproval } from "./use-fleet-approval";

type SendAnswer = (message: AppendMessage) => Promise<void>;
export type BindFleetQuestion = (answer: SendAnswer | null) => void;

// The gate supplies free text. Offer editable starts without guessing the answer.
const PREFERENCE = "My preference is ";
const DETAILS = "Could you explain the options and trade-offs?";

export function FleetQuestion({gate, bind, inline, onStart, onResolved}: {
  gate: SummaryApproval; bind?: BindFleetQuestion; inline: boolean; onStart: () => void; onResolved: () => void;
}) {
  const decision = useApprovalDecision(gate, onResolved);
  const [inputError, setInputError] = useState("");
  const send = useRef<SendAnswer | null>(null);
  useLayoutEffect(() => {
    send.current = async message => {
      const text = fleetMessageText(message).trim();
      if (!text || message.attachments?.length || message.content.some(part => part.type !== "text")) {
        setInputError("Reply with text to answer the question.");
        throw new MessageNotSentError();
      }
      setInputError("");
      onStart();
      const receipt = await decision.resolve(APPROVAL_DECISION.ANSWER, text);
      if (receipt?.outcome !== "answered") throw new MessageNotSentError();
    };
  });
  useLayoutEffect(() => {
    if (!bind) return;
    bind(async message => {
      if (!send.current) throw new MessageNotSentError();
      await send.current(message);
    });
    return () => {send.current = null; bind(null);};
  }, [bind]);

  const expired = (decision.feedback.kind === "open" ? decision.feedback.status : gate.status) === APPROVAL_STATUS.TIMED_OUT;
  return <div className="space-y-sm py-sm text-conversation leading-conversation" data-approval-gate={gate.gate_id}>
    {expired && <output className="block font-semibold text-(--provider-amber)">Question expired — reply to continue</output>}
    <FleetMarkdown external preserveBreaks>{gate.proposed_action}</FleetMarkdown>
    {expired && inline && bind && !decision.pending && !decision.locked ? <Button type="button" size="sm" variant="ghost" onClick={focusDraft}>Reply in chat</Button> : <output data-chat-loading={decision.pending} className="block text-label text-muted-foreground">
      {decision.checking ? "Checking status…" : decision.pending ? "Sending answer…" : bind ? "Reply in chat." : "Open the conversation to reply."}
    </output>}
    {inputError || decision.error ? <Alert variant="destructive">{inputError || decision.error}</Alert> : null}
    {inline && bind && !expired && !decision.pending && !decision.locked && <DraftStarters />}
    {decision.locked ? <Button type="button" size="sm" variant="ghost" disabled={decision.pending}
      onClick={() => void decision.checkStatus()}>Check status</Button> : null}
  </div>;
}

function DraftStarters() {
  const replaceable = useAuiState(({composer}) => composer.isEmpty || composer.text === PREFERENCE || composer.text === DETAILS);
  if (!replaceable) return null;
  return <fieldset aria-label="Add to your reply" className="grid min-w-0 gap-md pt-md summary:flex summary:flex-wrap">
    <ThreadPrimitive.Suggestion prompt={PREFERENCE} send={false} asChild>
      <Button variant="outline" size="sm" onClick={focusDraft}>My preference…</Button>
    </ThreadPrimitive.Suggestion>
    <ThreadPrimitive.Suggestion prompt={DETAILS} send={false} asChild>
      <Button variant="outline" size="sm" onClick={focusDraft}>Ask for details</Button>
    </ThreadPrimitive.Suggestion>
  </fieldset>;
}

function focusDraft(event: MouseEvent<HTMLButtonElement>) {
  event.currentTarget.closest("[data-aui-thread-root]")?.querySelector<HTMLTextAreaElement>('[data-aui-composer-type="thread"] textarea')?.focus();
}
