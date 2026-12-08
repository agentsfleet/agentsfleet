import type { ToolResult } from "../replies/fleetReplyMessage";
import type { CellState } from "./copy/tool-call-copy";
import { useToolCallElapsed } from "@assistant-ui/react";
import { formatMs } from "@/lib/utils";
import type { ReactNode } from "react";
import type { ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import { CopyButton, DashboardPanel, cn } from "@agentsfleet/design-system";
import { ToolCallBody } from "./FleetToolCallBody";
import { ToolCallInputPreview } from "./FleetToolInputElements";
import { CELL_STATE } from "./copy/tool-call-copy";
import { TOOL_BODY, TOOL_NAME, type ToolCopy } from "./presentation/tool-call-shape";
import { CELL_COPY } from "./presentation/tool-call-presentation";
import { httpReceipt } from "./presentation/tool-receipts";
import { subagentOutput } from "./SubagentOutput";
import { FleetPayloadDisclosure } from "../messages/FleetPayloadDisclosure";
import { InlineOutputToggle } from "@/components/domain/shared/chat/InlineOutputToggle";
import { clipMarked, stringArg } from "./presentation/tool-call-text";

export function ToolCallDetails({name, args, argsText, outcome, state, card, fullOutput, toggleOutput}: {
  card: ToolCopy; name: string; args: ToolArgs | undefined; argsText: string | undefined; outcome: ToolResult | undefined;
  state: CellState; fullOutput: ReactNode; toggleOutput: (() => void) | undefined;
}) {
  const status = CELL_COPY[state];
  const http = name === TOOL_NAME.HTTP_REQUEST ? httpReceipt(outcome) : undefined;
  const showOutcome = state !== CELL_STATE.SUCCEEDED;
  const structured = state === CELL_STATE.SUCCEEDED ? subagentOutput(name, outcome?.outputHead ?? outcome?.outputTail, args, outcome?.outputTail) : null;
  const plan = name === TOOL_NAME.UPDATE_PLAN && card.body.kind === TOOL_BODY.PLAN && card.body.steps.length > 0 && !showOutcome;
  const taskText = name === TOOL_NAME.TASK_INPUT ? stringArg(args, "text") : name === TOOL_NAME.TASK_START ? stringArg(args, "title") : undefined;
  return <DashboardPanel padding="none" className="overflow-hidden rounded-lg bg-card">
      <div className="flex items-center justify-between gap-sm border-b border-border px-lg py-sm text-label text-muted-foreground"><span>Action · {name}</span>{argsText === undefined ? null : <CopyButton value={argsText} label="Copy input" />}</div>
      <div className="space-y-sm px-lg py-md font-mono text-label leading-mono">
        <CallDuration running={state === CELL_STATE.RUNNING} />
        {taskText ? <p className="font-sans whitespace-pre-wrap wrap-anywhere">{clipMarked(taskText)}</p> : null}
        <ToolCallInputPreview copy={card} />
        {state === CELL_STATE.RUNNING ? null : structured ? <div className="space-y-xs font-sans">
          {structured}
          {fullOutput}
          {toggleOutput ? <InlineOutputToggle expanded={!!fullOutput} onToggle={toggleOutput} /> : null}
        </div> : plan ? null : <><h4 className="font-sans text-muted-foreground">{state === CELL_STATE.FAILED ? "Error" : "Output"}</h4>
          <ToolCallBody outcome={http?.output ?? outcome} fullOutput={fullOutput} toggleOutput={toggleOutput} /></>}
        {argsText === undefined ? null : <FleetPayloadDisclosure json={argsText} label="Recorded input" />}
      </div>
      {showOutcome || http ? <div className={cn("flex items-center justify-end gap-xs border-t border-border px-lg py-sm text-label", status.tone)} data-command-outcome="">
        {showOutcome ? <>{status.icon}<span>{status.label}</span>{" "}
          {outcome?.exitCode !== undefined && outcome.exitCode !== 0 ? <span>(exit {outcome.exitCode})</span> : null}</> : null}
        {http ? <span className="text-muted-foreground">{http.status}</span> : null}
      </div> : null}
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
