import type { ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import type { ToolResult } from "../replies/fleetReplyMessage";
import type { CellState } from "./copy/tool-call-copy";
import { useToolCallElapsed } from "@assistant-ui/react";
import { formatMs } from "@/lib/utils";
import { useMemo, type ReactNode } from "react";
import { CopyButton, DashboardPanel, cn } from "@agentsfleet/design-system";
import { ToolCallBody } from "./FleetToolCallBody";
import { ToolCallInputPreview } from "./FleetToolInputElements";
import { CELL_STATE, toolCopy } from "./copy/tool-call-copy";
import { ARGS_NOT_RECORDED, type ToolCopy } from "./presentation/tool-call-shape";
import { CELL_COPY } from "./presentation/tool-call-presentation";

export function ToolCallDetails({name, args, argsText, outcome, state, card, command, fullOutput, toggleOutput}: {
  command: boolean; card: ToolCopy | undefined; name: string; args: ToolArgs | undefined; argsText: string | undefined; outcome: ToolResult | undefined;
  state: CellState; fullOutput: ReactNode; toggleOutput: (() => void) | undefined;
}) {
  const changes = outcome?.changes;
  const copy = useMemo(() => card ?? toolCopy(name, args, changes), [card, name, args, changes]);
  const status = CELL_COPY[state];
  return <DashboardPanel padding="none" className="overflow-hidden rounded-lg bg-card">
      <div className="flex items-center justify-between gap-sm border-b border-border px-lg py-sm text-label text-muted-foreground"><span>Action · {name}</span>{argsText === undefined ? null : <CopyButton value={argsText} label="Copy input" />}</div>
      <div className="space-y-sm px-lg py-md font-mono text-label leading-mono">
        <CallDuration running={state === CELL_STATE.RUNNING} />
        {command ? null : <h4 className="font-sans text-muted-foreground">Input</h4>}
        {argsText === undefined ? ARGS_NOT_RECORDED : <>
          <pre className="max-h-64 overflow-auto whitespace-pre-wrap break-words">{argsText}</pre>
          {card ? null : <ToolCallInputPreview copy={copy} />}
        </>}
        {command || state === CELL_STATE.RUNNING ? null : <><h4 className="font-sans text-muted-foreground">{state === CELL_STATE.FAILED ? "Error" : "Output"}</h4>
          <ToolCallBody outcome={outcome} fullOutput={fullOutput} toggleOutput={toggleOutput} /></>}
      </div>
      <div className={cn("flex items-center justify-end gap-xs border-t border-border px-lg py-sm text-label", status.tone)} data-command-outcome="">
        {status.icon}
        <span>{status.label}</span>
        {outcome?.exitCode !== undefined && outcome.exitCode !== 0 ? <span>(exit {outcome.exitCode})</span> : null}
      </div>
    </DashboardPanel>;
}


/** The native part clock only runs while its details are mounted. */
function CallDuration({running}: {running: boolean}) {
  const elapsedMs = useToolCallElapsed();
  if (elapsedMs === undefined) return null;
  return <p data-tool-duration="" aria-hidden={running || undefined} className="font-sans text-label tabular-nums text-muted-foreground">
    {running ? "Elapsed" : "Duration"} {formatMs(elapsedMs)}
  </p>;
}
