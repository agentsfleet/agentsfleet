"use client";

import { useState, type ReactNode } from "react";
import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
} from "@agentsfleet/design-system";

import { formatSeconds } from "@/lib/utils";
import { ChatProgressLabel } from "../../shared/chat/ChatProgressLabel";

// The reasoning group of a reply, as one chip: "Thinking · 3s <latest
// sentence>" while it streams, "Thought · 8.5s" once the answer starts. The
// library decides live or settled (the group's status); the row decides how
// long (its reasoning span, stamped where it survives a remount).

export const THOUGHT_LIVE_LABEL = "Thinking";
export const THOUGHT_LABEL = "Thought";
const THOUGHT_VALUE = "thought";
const DURATION_SEPARATOR = " · ";
// Only the tail can hold the latest sentence; scanning more costs every frame.
const SENTENCE_TAIL_CHARS = 400;
const SENTENCES = new Intl.Segmenter("en", { granularity: "sentence" });

export type FleetThoughtProps = {
  live: boolean;
  reasoning: string;
  startedAtMs: number | null;
  endedAtMs: number | null;
  children: ReactNode;
};

/**
 * Keep reasoning collapsed until requested. Stream updates never change the
 * reader's choice or move the answer by opening and folding a growing panel.
 * Closed content unmounts, so a long thought leaves no hidden DOM behind.
 */
export function FleetThought({ live, reasoning, startedAtMs, endedAtMs, children }: FleetThoughtProps) {
  const [value, setValue] = useState("");
  return (
    <Accordion type="single" collapsible value={value} onValueChange={setValue} className="mb-md">
      <AccordionItem value={THOUGHT_VALUE} className="border-0">
        <AccordionTrigger className="min-h-9 min-w-0 py-xs text-label font-normal text-text-dim max-sm:min-h-11 pointer-coarse:min-h-11 hover:no-underline">
          {live ? (
            <LiveLabel reasoning={reasoning} startedAtMs={startedAtMs} />
          ) : (
            <span>
              {THOUGHT_LABEL}
              {startedAtMs !== null && endedAtMs !== null
                ? `${DURATION_SEPARATOR}${formatSeconds(endedAtMs - startedAtMs)}`
                : null}
            </span>
          )}
        </AccordionTrigger>
        <AccordionContent>
          {children}
        </AccordionContent>
      </AccordionItem>
    </Accordion>
  );
}

function LiveLabel({ reasoning, startedAtMs }: { reasoning: string; startedAtMs: number | null }) {
  return (
    <ChatProgressLabel label={THOUGHT_LIVE_LABEL} startedAtMs={startedAtMs ?? undefined}>
      <span data-thought-preview="" aria-hidden="true" className="min-w-0 flex-1 truncate text-text-subtle">{latestSentence(reasoning)}</span>
    </ChatProgressLabel>
  );
}


/** The last sentence of the reasoning so far, whole or still arriving. */
export function latestSentence(text: string): string {
  let latest = "";
  for (const { segment } of SENTENCES.segment(text.slice(-SENTENCE_TAIL_CHARS))) {
    const trimmed = segment.trim();
    if (trimmed.length > 0) latest = trimmed;
  }
  return latest;
}
