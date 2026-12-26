import type { ToolResult } from "../../replies/fleetReplyMessage";
import type { NumberedRow } from "../FleetOutputLine";
import { CLIP_MARK, outputLines } from "./tool-call-text";

type Kept = Pick<ToolResult, "outputHead" | "outputTail" | "outputLineCount">;

/** What the trace kept: the head from line 1, then the tail where it falls,
 * the gap marked and any line both ends hold shown once. */
export function keptRows(outcome: Kept | undefined): NumberedRow[] {
  const head = outputLines(outcome?.outputHead ?? "");
  const tail = outputLines(outcome?.outputTail ?? "");
  const rows: NumberedRow[] = head.map((text, index) => ({ number: index + 1, text }));
  const count = outcome?.outputLineCount;
  if (count === undefined || tail.length === 0) return rows;
  const firstTail = count - tail.length + 1;
  const firstShown = Math.max(firstTail, head.length + 1);
  if (firstShown > head.length + 1) rows.push({ number: null, text: "" });
  return [...rows, ...tail.slice(firstShown - firstTail).map((text, index) => ({ number: firstShown + index, text }))];
}

/** How many lines the trace left out of `outcome`. */
export function linesLeftOut(outcome: Kept | undefined): number {
  return Math.max(0, (outcome?.outputLineCount ?? 0) - keptRows(outcome).filter((row) => row.number !== null).length);
}

/** The same as plain text, the gap said in words where lines are missing. */
export function keptText(outcome: Kept): string {
  const { outputHead, outputTail, outputLineCount } = outcome;
  if (outputLineCount === undefined) return [outputHead, outputTail].filter(Boolean).join(`\n${CLIP_MARK}\n`);
  const missing = linesLeftOut(outcome);
  const gap = `${CLIP_MARK} ${missing} ${missing === 1 ? "line" : "lines"} not shown`;
  const rows = keptRows(outcome).map((row) => (row.number === null ? gap : row.text));
  // With no tail kept, the lines left out are the last ones.
  return (missing > 0 && !outputTail ? [...rows, gap] : rows).join("\n");
}
