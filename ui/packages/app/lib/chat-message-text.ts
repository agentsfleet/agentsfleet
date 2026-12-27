import type { AppendMessage, QuoteInfo } from "@assistant-ui/react";
import { TurnUploadSchema, type TurnUpload } from "./api/message-files";
import { parseChatAddress } from "./chat-address";
import { z } from "zod";

/** A retry repeats an earlier request even when the composer is answering a question. */
export const RETRIED_REQUEST = "retriedRequest";
/** Saved upload references carried on a transcript retry so files are reused without re-uploading. */
export const RETRIED_UPLOADS = "retriedUploads";

export type RetriedUploads = {
  readonly ids: readonly string[];
  readonly uploads: readonly TurnUpload[];
};

const RetriedUploadsSchema = z.object({
  ids: z.array(z.string().trim().min(1)).min(1),
  uploads: z.array(TurnUploadSchema).default([]),
});

/** Reads validated upload references carried on a transcript retry message. */
export function readRetriedUploads(message: AppendMessage): RetriedUploads | undefined {
  const parsed = RetriedUploadsSchema.safeParse(message.metadata.custom[RETRIED_UPLOADS]);
  return parsed.success ? parsed.data : undefined;
}

type Draft = {text: string; quote?: QuoteInfo};
const Quote = z.object({text: z.string(), messageId: z.string().optional()});

/** Preserve native quote identity when restoring a failed queue submission. */
export function chatMessageDraft(message: AppendMessage): Draft {
  const text = message.content.flatMap(part => part.type === "text" ? [part.text] : []).join("\n");
  const parsed = Quote.safeParse(message.metadata.custom.quote);
  if (!parsed.success) return {text};
  const quote = parsed.data;
  return quote.messageId === undefined ? {text: fleetComposerText({text, quote})}
    : {text, quote: {text: quote.text, messageId: quote.messageId}};
}

/** Draft recovery, byte limits and delivery compare the same native quote payload. */
function chatComposerText({text, quote}: {text: string; quote?: {text: string}}): string {
  if (!quote?.text.trim()) return text;
  const quoted = quote.text.replaceAll("\r\n", "\n").split("\n").map(line => `> ${line}`).join("\n");
  return `${quoted}\n\n${text}`;
}

/** Address the recipient before serializing a quote, so the quote is sent to that fleet. */
export function fleetComposerText(draft: {text: string; quote?: {text: string}}): string {
  const address = draft.quote?.text.trim() && parseChatAddress(draft.text);
  if (!address) return chatComposerText(draft);
  return `@${address.name} ${chatComposerText({...draft, text: address.rest})}`;
}

export function fleetMessageText(message: AppendMessage): string {
  return fleetComposerText(chatMessageDraft(message));
}
