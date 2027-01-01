import type { ReactNode } from "react";
import type { ToolResult } from "../replies/fleetReplyMessage";
import type { CellState } from "./copy/tool-call-copy";
import { TerminalBlock } from "@/components/assistant-ui/TerminalBlock";
import { InlineOutputToggle } from "@/components/domain/shared/chat/InlineOutputToggle";
import { CELL_STATE, moreLinesLabel, outputPreview } from "./copy/tool-call-copy";
import { sessionReceipt } from "./presentation/tool-receipts";

/** Recorded results drive the upstream terminal; a missing exit code stays missing. */
export function FleetCommandResult({command, inputClipped, outcome, state, fullOutput, toggleOutput}: {
  command: string; inputClipped: boolean; outcome: ToolResult | undefined; state: CellState;
  fullOutput: ReactNode; toggleOutput: (() => void) | undefined;
}) {
  const session = state === CELL_STATE.SETTLED ? sessionReceipt(outcome) : undefined;
  const output = session?.output ?? outcome;
  const preview = outputPreview(output?.outputHead, output?.outputLineCount, output?.status, output?.outputTail);
  const expanded = !!fullOutput;
  const canToggle = toggleOutput && (expanded || inputClipped || preview.hiddenLines > 0 || preview.cut);
  return <div className="space-y-xs" aria-label="Command result">
    <TerminalBlock command={command} lines={preview.rows}
      done={state !== CELL_STATE.RUNNING} outcome={state === CELL_STATE.SETTLED ? "unconfirmed" : state === CELL_STATE.RUNNING ? undefined : state}
      exitCode={outcome?.exitCode} sessionId={session?.id} truncated={preview.cut} fullOutput={fullOutput}>
      {!expanded && preview.note ? <p className="text-label text-muted-foreground">{preview.note}</p> : null}
      {canToggle || (!expanded && preview.hiddenLines > 0) ? <div className="flex items-center gap-sm">
        {!expanded && preview.hiddenLines > 0 ? <span className="shrink-0 whitespace-nowrap text-label text-muted-foreground">{moreLinesLabel(preview.hiddenLines)}</span> : null}
        {canToggle ? <InlineOutputToggle expanded={expanded} onToggle={toggleOutput} /> : null}
      </div> : null}
    </TerminalBlock>
  </div>;
}
