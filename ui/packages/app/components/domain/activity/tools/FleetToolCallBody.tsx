import type { ReactNode } from "react";
import { CopyButton, cn } from "@agentsfleet/design-system";

import type { FileChange } from "@/lib/streaming/fleet-stream-tool-trace";
import { moreLinesLabel, type OutputPreview as Preview } from "./copy/tool-call-copy";
import type { DiffRow } from "./diff/tool-call-diff";
import { CodeDiff } from "@/components/assistant-ui/CodeDiff";
import { InlineOutputToggle } from "@/components/domain/shared/chat/InlineOutputToggle";

// Recorded input previews and returned output stay in separate disclosures.
// Output is rendered as text nodes, never markup.

/** The minus a count of removed lines reads with. */
export const MINUS = "−";
/** Under output the runner kept only the edges of: a long line, or a few. */
export const OUTPUT_CUT_LABEL = "… output continues";
export const OUTPUT_RAIL = "└";
const RAIL_ROW = "flex min-w-0 gap-xs";
const RAIL_TEXT = "min-w-0 whitespace-pre-wrap break-words";

export function ToolPreviewCopy({preview}: {preview: Preview}) {
  if (preview.rows.length === 0) return null;
  const partial = preview.hiddenLines > 0 || preview.cut;
  const label = partial ? "Copy output preview" : "Copy output";
  return <CopyButton value={preview.rows.join("\n")} label={label} />;
}

/** Only the recorded result belongs under Output or Error. */
export function ToolCallBody({preview, inputClipped, fullOutput, toggleOutput}: {
  preview: Preview; inputClipped: boolean; fullOutput: ReactNode; toggleOutput: (() => void) | undefined;
}) {
  const expanded = !!fullOutput;
  return <div className="flex min-w-0 flex-col gap-xs">
    {expanded ? fullOutput : <OutputPreview preview={preview} />}
    {toggleOutput && (expanded || inputClipped || preview.hiddenLines > 0 || preview.cut)
      ? <InlineOutputToggle expanded={expanded} onToggle={toggleOutput} /> : null}
  </div>;
}
/** Each file an edit changed and the lines it gained and lost, as the runner
 * recorded them. */
export function ChangedFiles({changes}: {changes: readonly FileChange[]}) {
  return <>
    {changes.map((change, index) => <RailRow key={`${index}-${change.path}`} glyph={index === 0 ? OUTPUT_RAIL : null}>
      <span data-changed-file="">{change.path}</span>{" "}
      <span className="tabular-nums text-success">+{change.added}</span>{" "}
      <span className="tabular-nums text-destructive">{MINUS}{change.removed}</span>
    </RailRow>)}
  </>;
}

/** The lines an edit's recorded `changes` gained and lost, over every file. */
export function changeTotals(changes: readonly FileChange[]): {added: number; removed: number} {
  return {
    added: changes.reduce((sum, change) => sum + change.added, 0),
    removed: changes.reduce((sum, change) => sum + change.removed, 0),
  };
}

/** An edit's text, tinted by side. The header counts are the recorded
 * `changes`' totals, absent when none were recorded, and left to the cell's
 * header once the edit is confirmed. */
export function DiffRows({rows, changes, filename, confirmed}: {rows: readonly DiffRow[]; changes: readonly FileChange[]; filename?: string | undefined; confirmed?: boolean}) {
  const label = confirmed === false ? "Requested changes" : "Changes";
  const {added, removed} = changeTotals(changes);
  return <CodeDiff filename={filename ? `${filename} · ${label}` : label} showCounts={changes.length > 0 && confirmed !== true} additions={added} deletions={removed} lines={rows} />;
}

function OutputPreview({preview}: {preview: Preview}) {
  return (
    <>
      {preview.rows.map((row, index) => <RailRow key={index} glyph={index === 0 ? OUTPUT_RAIL : null}>{row}</RailRow>)}
      {preview.note === null ? null : <RailRow glyph={OUTPUT_RAIL}>{preview.note}</RailRow>}
      {preview.hiddenLines > 0 ? (
        <RailRow glyph={null}>{moreLinesLabel(preview.hiddenLines)}</RailRow>
      ) : null}
      {preview.cut ? <RailRow glyph={null}>{OUTPUT_CUT_LABEL}</RailRow> : null}
    </>
  );
}

/** One line under the header; a row with no glyph keeps the rail's width so
 * its text lines up with the row above. */
export function RailRow({ glyph, children }: { glyph: string | null; children: ReactNode }) {
  return (
    <span className={RAIL_ROW}>
      <span aria-hidden="true" className={cn("shrink-0 text-text-dim", glyph === null && "invisible")}>{glyph ?? OUTPUT_RAIL}</span>
      <span className={RAIL_TEXT}>{children}</span>
    </span>
  );
}
