import { z } from "zod";

const taskId = z.uuidv7();

/** A readable native quote. Only the fleet can choose to call task_input. */
export function taskQuote({id, title}: {id: string; title: string}, messageId = `task:${id}`) {
  return {messageId, text: `Task: ${title.replace(/\s+/gu, " ").trim()} (${id})`};
}

export function readTaskQuote(text?: string) {
  if (!text?.startsWith("Task: ")) return;
  const match = /^Task: (.+) \(([^()]+)\)$/u.exec(text);
  if (match?.[1] && match[2] && taskId.safeParse(match[2]).success) return {title: match[1], id: match[2]};
}

export function splitTaskReply(text: string, hasUploads = false) {
  if (!text.startsWith("> Task: ")) return;
  const end = text.indexOf("\n\n");
  if (end < 0 && !hasUploads) return;
  const task = readTaskQuote(end < 0 ? text.slice(2) : text.slice(2, end));
  if (task) return {...task, text: end < 0 ? "" : text.slice(end + 2)};
}
