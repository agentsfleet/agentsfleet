"use client";

import { useLayoutEffect, useRef, useState } from "react";
import { MessageNotSentError, type AppendMessage } from "@assistant-ui/react";
import { Alert, Button } from "@agentsfleet/design-system";
import { APPROVAL_DECISION } from "@/lib/api/approvals-types";
import { fleetMessageText } from "@/lib/chat-message-text";
import { useApprovalDecision } from "./use-approval-decision";
import { useDisplayedQuestion } from "./FleetQuestionPresentation";
import type { SummaryApproval } from "./use-fleet-approval";

type SendAnswer = (message: AppendMessage) => Promise<void>;
export type BindFleetQuestion = (answer: SendAnswer | null) => void;

export function FleetQuestion({gate, bind, onStart, onResolved}: {
  gate: SummaryApproval; bind?: BindFleetQuestion; onStart: () => void; onResolved: () => void;
}) {
  useDisplayedQuestion(gate.proposed_action);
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

  return <div className="space-y-sm py-sm text-body-sm" data-approval-gate={gate.gate_id}>
    <p className="whitespace-pre-wrap wrap-anywhere">{gate.proposed_action}</p>
    <output className="block text-label text-muted-foreground">
      {decision.pending ? "Sending answer…" : bind ? "Reply in chat." : "Open the conversation to reply."}
    </output>
    {inputError || decision.error ? <Alert variant="destructive">{inputError || decision.error}</Alert> : null}
    {decision.locked ? <Button type="button" size="sm" variant="ghost" disabled={decision.pending}
      onClick={() => void decision.checkStatus()}>Check status</Button> : null}
  </div>;
}
