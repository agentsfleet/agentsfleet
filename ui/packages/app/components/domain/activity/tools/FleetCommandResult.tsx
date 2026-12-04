import type { ReactNode } from "react";
import type { ToolResult } from "../replies/fleetReplyMessage";
import type { CellState } from "./copy/tool-call-copy";
import { TerminalBlock } from "@/components/assistant-ui/TerminalBlock";
import { InlineOutputToggle } from "@/components/domain/shared/chat/InlineOutputToggle";
import { CELL_STATE, moreLinesLabel, outputPreview } from "./copy/tool-call-copy";

/** Recorded results drive the upstream terminal; a missing exit code stays missing. */
export function FleetCommandResult({command, commandLinesHidden, outcome, state, fullOutput, toggleOutput}: {
  command: string; commandLinesHidden: number; outcome: ToolResult | undefined; state: CellState;
  fullOutput: ReactNode; toggleOutput: (() => void) | undefined;
}) {
  const preview = outputPreview(outcome?.outputHead, outcome?.outputLineCount, outcome?.status, outcome?.outputTail);
  const expanded = !!fullOutput;
  return <div className="space-y-xs" aria-label="Command result">
    <TerminalBlock command={command} lines={preview.rows}
      done={state !== CELL_STATE.RUNNING} outcome={state === CELL_STATE.SETTLED ? "unconfirmed" : state === CELL_STATE.RUNNING ? undefined : state}
      commandLinesHidden={commandLinesHidden} exitCode={outcome?.exitCode} truncated={preview.cut} fullOutput={fullOutput} />
    {!expanded && preview.note ? <p className="text-label text-muted-foreground">{preview.note}</p> : null}
    <div className="flex items-center gap-sm empty:hidden">
      {!expanded && preview.hiddenLines > 0 ? <span className="text-label text-muted-foreground">{moreLinesLabel(preview.hiddenLines)}</span> : null}
      {toggleOutput && (expanded || preview.hiddenLines > 0 || preview.cut)
        ? <InlineOutputToggle expanded={expanded} onToggle={toggleOutput} /> : null}
    </div>
  </div>;
}
