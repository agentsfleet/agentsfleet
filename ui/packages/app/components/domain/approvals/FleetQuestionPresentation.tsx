"use client";

import { createContext, useContext, useLayoutEffect, useState, type ReactNode } from "react";
import { useAuiState, type ThreadMessage } from "@assistant-ui/react";
import { APPROVAL_GATE_TYPE } from "@/lib/api/approvals-types";
import { TOOL_NAME } from "../activity/tools/presentation/tool-call-shape";
import type { SummaryApproval } from "./use-fleet-approval";

// A null pending status means the current read is unverified.
type RequestPresentation = {gate: SummaryApproval | null; pending: boolean | null};
const UNVERIFIED_REQUEST: RequestPresentation = {gate: null, pending: null};
const DisplayGate = createContext<((request: RequestPresentation) => void) | null>(null);
const PendingRequest = createContext<boolean | null>(null);
export const HasCurrentRequest = createContext(false);
export const QuestionEchoMessage = createContext<string | null>(null);

/** The authenticated gate owns its prompt while the adjacent asking reply is displayed. */
export function FleetQuestionPresentation({children}: {children: ReactNode}) {
  const [{gate, pending}, setRequest] = useState(UNVERIFIED_REQUEST);
  const question = gate?.gate_type === APPROVAL_GATE_TYPE.QUESTION ? gate.proposed_action : null;
  const echo = useAuiState(s => questionEcho(s.thread.messages.at(-1), question));
  return <DisplayGate value={setRequest}>
    <PendingRequest value={pending}>
      <HasCurrentRequest value={gate !== null}><QuestionEchoMessage value={echo}>{children}</QuestionEchoMessage></HasCurrentRequest>
    </PendingRequest>
  </DisplayGate>;
}

export function usePendingFleetRequest(count: number) {
  return useContext(PendingRequest) ?? (count > 0);
}

export function useDisplayedGate(gate: SummaryApproval | null, pending: boolean | null, inline: boolean) {
  const display = useContext(DisplayGate);
  useLayoutEffect(() => {
    if (!display || !inline) return;
    display({gate, pending});
    return () => display(UNVERIFIED_REQUEST);
  }, [display, gate, inline, pending]);
}

export function questionEcho(message: ThreadMessage | undefined, question: string | null): string | null {
  if (!question || message?.role !== "assistant" || message.status.type !== "complete") return null;
  if (!message.content.some(part => part.type === "tool-call" && part.toolName === TOOL_NAME.ASK_USER)) return null;
  const texts = message.content.filter(part => part.type === "text");
  return texts.length === 1 && texts.some(part => part.text.trim() === question.trim()) ? message.id : null;
}
