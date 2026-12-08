"use client";

import { createContext, useContext, useLayoutEffect, useState, type ReactNode } from "react";
import { useAuiState, type ThreadMessage } from "@assistant-ui/react";
import { TOOL_NAME } from "../activity/tools/presentation/tool-call-shape";

const DisplayQuestion = createContext<((question: string | null) => void) | null>(null);
export const QuestionEchoMessage = createContext<string | null>(null);

/** The authenticated gate owns its prompt while the adjacent asking reply is displayed. */
export function FleetQuestionPresentation({children}: {children: ReactNode}) {
  const [question, setQuestion] = useState<string | null>(null);
  const echo = useAuiState(s => questionEcho(s.thread.messages.at(-1), question));
  return <DisplayQuestion value={setQuestion}><QuestionEchoMessage value={echo}>{children}</QuestionEchoMessage></DisplayQuestion>;
}

export function useDisplayedQuestion(question: string) {
  const display = useContext(DisplayQuestion);
  useLayoutEffect(() => {
    if (!display) return;
    display(question);
    return () => display(null);
  }, [display, question]);
}

export function questionEcho(message: ThreadMessage | undefined, question: string | null): string | null {
  if (!question || message?.role !== "assistant" || message.status.type !== "complete") return null;
  if (!message.content.some(part => part.type === "tool-call" && part.toolName === TOOL_NAME.ASK_USER)) return null;
  const texts = message.content.filter(part => part.type === "text");
  return texts.length === 1 && texts.some(part => part.text.trim() === question.trim()) ? message.id : null;
}
