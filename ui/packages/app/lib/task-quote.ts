import type { z } from "zod";
import { DurableTaskId } from "./api/tasks";

/** A readable native quote. Only the fleet can choose to call task_input. */
export function taskQuote({id, title}: {id: z.infer<typeof DurableTaskId>; title: string}, messageId = `task:${id}`) {
  return {messageId, text: `Task: ${title.replace(/\s+/gu, " ").trim()} (${id})`};
}

export function readTaskQuote(text?: string) {
  if (!text?.startsWith("Task: ")) return;
  const match = /^Task: (.+) \(([^()]+)\)$/u.exec(text);
  const id = match && DurableTaskId.safeParse(match[2]).data;
  if (match?.[1] && id) return {title: match[1], id};
}

export function splitTaskReply(text: string, hasUploads = false) {
  if (!text.startsWith("> Task: ")) return;
  const end = text.indexOf("\n\n");
  if (end < 0 && !hasUploads) return;
  const task = readTaskQuote(end < 0 ? text.slice(2) : text.slice(2, end));
  if (task) return {...task, text: end < 0 ? "" : text.slice(end + 2)};
}
