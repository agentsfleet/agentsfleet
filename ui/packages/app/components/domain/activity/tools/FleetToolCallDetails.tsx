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
import { WebSources } from "../../conversation/summary/RunResources";
import { httpReceipt, sessionReceipt, scheduleReceipt } from "./presentation/tool-receipts";
import { subagentOutput } from "./SubagentOutput";
import { FleetPayloadDisclosure } from "../messages/FleetPayloadDisclosure";
import { InlineOutputToggle } from "@/components/domain/shared/chat/InlineOutputToggle";
import { clipMarked, mayBeClipped, stringArg } from "./presentation/tool-call-text";

export function ToolCallDetails({name, args, argsText, outcome, state, card, fullOutput, toggleOutput}: {
  card: ToolCopy; name: string; args: ToolArgs | undefined; argsText: string | undefined; outcome: ToolResult | undefined;
  state: CellState; fullOutput: ReactNode; toggleOutput: (() => void) | undefined;
}) {
  const status = CELL_COPY[state];
  const http = name === TOOL_NAME.HTTP_REQUEST ? httpReceipt(outcome) : undefined;
  const schedule = scheduleReceipt(name, outcome);
  const session = name === TOOL_NAME.WRITE_STDIN ? sessionReceipt(outcome) : undefined;
  const web = state === CELL_STATE.SUCCEEDED && (name === TOOL_NAME.WEB_SEARCH || name === TOOL_NAME.WEB_FETCH) && outcome?.sources;
  const sourcesOnly = web && web.length > 0 && !(outcome.outputHead || outcome.outputTail || outcome.outputLineCount);
  const exit = name === TOOL_NAME.WRITE_STDIN ? outcome?.exitCode : undefined;
  const showOutcome = state !== CELL_STATE.SUCCEEDED;
  const structured = state === CELL_STATE.SUCCEEDED ? subagentOutput(name, outcome?.outputHead ?? outcome?.outputTail, args, outcome?.outputTail) : null;
  const plan = name === TOOL_NAME.UPDATE_PLAN && card.body.kind === TOOL_BODY.PLAN && card.body.steps.length > 0 && !showOutcome ? card.body : undefined;
  const shortenedPlan = plan && (
    mayBeClipped(plan.explanation ?? "") ||
    plan.steps.some(({step}) => mayBeClipped(step)) ||
    (outcome?.outputLineCount ?? 0) > plan.steps.length + Number(Boolean(plan.explanation))
  );
  const taskText = name === TOOL_NAME.TASK_INPUT ? stringArg(args, "text") : name === TOOL_NAME.TASK_START ? stringArg(args, "title") : undefined;
  let body: ReactNode = null;
  if (plan || structured) {
    body = <div className="space-y-xs font-sans">
      {structured}
      {fullOutput}
      {toggleOutput && (!plan || shortenedPlan) ? <InlineOutputToggle expanded={!!fullOutput} onToggle={toggleOutput} /> : null}
    </div>;
  } else if (schedule && state !== CELL_STATE.RUNNING) {
    body = <>
      <p className="font-sans wrap-anywhere">{schedule.description}</p>
      {schedule.last_error ? <p className="font-sans text-destructive wrap-anywhere">{schedule.last_error}</p> : null}
      <FleetPayloadDisclosure json={schedule.raw} label="Recorded output" />
    </>;
  } else if (state !== CELL_STATE.RUNNING && !sourcesOnly) {
    body = <><h4 className="font-sans text-muted-foreground">{state === CELL_STATE.FAILED ? "Error" : "Output"}</h4>
      <ToolCallBody outcome={http?.output ?? session?.output ?? outcome} fullOutput={fullOutput} toggleOutput={toggleOutput} /></>;
  }
  return <DashboardPanel padding="none" className="overflow-hidden rounded-lg bg-card">
      <div className="flex items-center justify-between gap-sm border-b border-border px-lg py-sm text-label text-muted-foreground"><span>Action · {name}</span>{argsText === undefined ? null : <CopyButton value={argsText} label="Copy input" />}</div>
      <div className="space-y-sm px-lg py-md font-mono text-label leading-mono">
        <CallDuration running={state === CELL_STATE.RUNNING} />
        {taskText ? <p className="font-sans whitespace-pre-wrap wrap-anywhere">{clipMarked(taskText)}</p> : null}
        {web && web.length > 0 ? <div className="font-sans" aria-label="Recorded web sources"><WebSources pages={web} /></div> : null}
        {plan && fullOutput ? null : <ToolCallInputPreview copy={card} />}
        {body}
        {argsText === undefined ? null : <FleetPayloadDisclosure json={argsText} label="Recorded input" />}
      </div>
      {showOutcome || http || exit !== undefined ? <div className={cn("flex items-center justify-end gap-xs border-t border-border px-lg py-sm text-label", status.tone)} data-command-outcome="">
        {session ? <span>Process running when recorded · session {session.id}</span> : showOutcome ? <>{status.icon}<span>{status.label}</span>{" "}
          {outcome?.exitCode !== undefined && outcome.exitCode !== 0 ? <span>(exit {outcome.exitCode})</span> : null}</> : null}
        {!showOutcome && exit !== undefined ? <span>exit {exit}</span> : null}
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
