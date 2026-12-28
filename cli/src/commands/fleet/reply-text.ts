import { ColorMode } from "../../output/capability.ts";
import { Effect } from "effect";
import { isString } from "../../lib/guards.ts";
import { ui } from "../../output/index.ts";
import { type Output, type OutputShape, OUTPUT_FORMAT } from "../../services/output.ts";
import { effortNotice } from "./effort.ts";
import { activityText } from "./task-activity.ts";

/** Render whole answers only. Pipes and dumb terminals keep the Markdown source. */
export function replyText(raw: string, screen: OutputShape["screen"]): string {
  const text = activityText(raw);
  if (!screen) return text;
  const columns = screen.stream.columns;
  const rendered = Bun.markdown.ansi(text, {
    colors: screen.style.mode !== ColorMode.NONE,
    ...(columns && {columns}),
    hyperlinks: false,
    kittyGraphics: false,
  });
  // Character references can reintroduce directional controls during parsing.
  const safe = rendered.replace(/[\u202a-\u202e\u2066-\u2069]/gu, "").replace(/\n$/u, "");
  // Native tables and code fences can still exceed the available width.
  return columns ? Bun.wrapAnsi(safe, columns, {hard: true, wordWrap: false, trim: false}) : safe;
}

export const textPrinter = (output: Output) => (line: string): void => {
  if (output.format === OUTPUT_FORMAT.text) Effect.runSync(output.info(line));
};

/** Answer chunks split words arbitrarily. Keep them together until activity or settlement. */
export function replyPrinter(output: Output, printLine: (line: string) => void) {
  const write = output.format === OUTPUT_FORMAT.text ? output.write : undefined;
  let streamed = "";
  let open = false;
  let interleaved = false;
  let completed = false;
  let notified = false;
  const flush = () => {
    if (open && !streamed.endsWith("\n") && write) Effect.runSync(write("\n"));
    open = false;
  };
  return {
    chunk(raw: string) {
      const text = activityText(raw);
      if (!text) return;
      if (!write) { printLine(`${ui.dim("[claw]")} ${text}`); return; }
      if (!open) printLine(streamed ? "Reply continued" : "Final reply:");
      Effect.runSync(write(text));
      streamed += text;
      open = true;
    },
    complete(raw: unknown, fallback: unknown) {
      flush();
      // Either the completion or its saved detail may carry the notice first.
      const notice = notified ? undefined : effortNotice(fallback);
      if (notice) {
        printLine(notice);
        notified = true;
      }
      // The daemon can omit an oversized final reply. The existing detail
      // read can supply it, but must never repeat a complete inline answer.
      if (completed || !isString(raw) || !raw) return;
      completed = true;
      const final = activityText(raw);
      if (interleaved || final.trim() !== streamed.trim()) printLine(`Final reply:\n${replyText(raw, output.screen)}`);
    },
    breakForActivity() {
      interleaved ||= open;
      flush();
    },
    reset() {
      flush();
      streamed = "";
      interleaved = false;
      completed = false;
      notified = false;
    },
    flush,
  };
}
