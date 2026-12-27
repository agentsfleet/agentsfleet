"use client";

import type { MouseEvent } from "react";
import { readTaskQuote } from "@/lib/task-quote";
import { type QuoteInfo, ComposerPrimitive, useAui, useAuiState } from "@assistant-ui/react";
import { QuotesIcon, XIcon } from "@phosphor-icons/react/ssr";
import { Button } from "@agentsfleet/design-system";

export function useQuoteReply(quote: QuoteInfo) {
  const aui = useAui();
  const disabled = useAuiState(state => state.thread.isDisabled);
  return {disabled, onClick(event: MouseEvent<HTMLButtonElement>) {
    aui.thread.composer().setQuote(quote);
    focusInput(event);
  }};
}

export function QuoteReply({text}: {text: string}) {
  const messageId = useAuiState(state => state.message.id);
  const reply = useQuoteReply({text, messageId});
  return <Button variant="ghost" size="icon-sm" aria-label="Quote reply" title="Quote reply" {...reply}>
    <QuotesIcon aria-hidden="true" />
  </Button>;
}

export function ComposerQuote() {
  const task = readTaskQuote(useAuiState(state => state.composer.quote?.text));
  return <ComposerPrimitive.Quote className="mb-md flex items-start gap-md rounded-sm border-l-2 border-border-strong bg-muted px-lg py-md">
    {task ? <output className="min-w-0 flex-1 truncate text-label">Replying to {task.title}</output> : <ComposerPrimitive.QuoteText className="line-clamp-3 min-w-0 flex-1 whitespace-pre-wrap break-words text-label text-muted-foreground" />}
    <ComposerPrimitive.QuoteDismiss asChild><Button onClick={focusInput} variant="ghost" size="icon-sm" aria-label={task ? "Cancel task reply" : "Remove quote"}><XIcon aria-hidden="true" /></Button></ComposerPrimitive.QuoteDismiss>
  </ComposerPrimitive.Quote>;
}

function focusInput(event: MouseEvent<HTMLButtonElement>) {
  event.currentTarget.closest("[data-aui-thread-root]")?.querySelector<HTMLTextAreaElement>('[data-aui-composer-type="thread"] textarea')?.focus();
}
