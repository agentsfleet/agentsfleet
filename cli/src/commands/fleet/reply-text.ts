import { ColorMode } from "../../output/capability.ts";
import type { OutputShape } from "../../services/output.ts";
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
