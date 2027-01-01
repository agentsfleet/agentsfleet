import type { ToolResult } from "../replies/fleetReplyMessage";
import type { CellState } from "./copy/tool-call-copy";
import { useToolCallElapsed } from "@assistant-ui/react";
import { formatMs } from "@/lib/utils";
import type { ReactNode } from "react";
import type { ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import { OutputPanel, Time, cn } from "@agentsfleet/design-system";
import { CompactToolResult, compactResult, resourceList } from "./CompactToolResult";
import { ToolCallBody, ToolPreviewCopy } from "./FleetToolCallBody";
import { ToolDisclosure } from "./ToolDisclosure";
import { ToolCallInputPreview } from "./FleetToolInputElements";
import { CELL_STATE, outputPreview } from "./copy/tool-call-copy";
import { TOOL_BODY, TOOL_NAME, type ToolCopy } from "./presentation/tool-call-shape";
import type { ActivityKind } from "./presentation/tool-catalog-activity";
import { CELL_COPY, receiptIcon, receiptPanelTitle } from "./presentation/tool-call-presentation";
import { WebSources } from "../../conversation/summary/RunResources";
import { httpReceipt, processStatus, scheduleReceipt, withPrintedLines } from "./presentation/tool-receipts";
import { subagentOutput } from "./SubagentOutput";
import { FleetPayloadDisclosure } from "../messages/FleetPayloadDisclosure";
import { FleetMarkdown } from "../../shared/chat/FleetMarkdown";
import { InlineOutputToggle } from "@/components/domain/shared/chat/InlineOutputToggle";
import { incompleteInput, isClipped, stringArg } from "./presentation/tool-call-text";

// The runner can drop the whole argument preview. Only known tools that require
// input can distinguish that from a call made with no arguments.
const REQUIRES_INPUT: ReadonlySet<string> = new Set([
  TOOL_NAME.HTTP_REQUEST, TOOL_NAME.WEB_FETCH, TOOL_NAME.WEB_SEARCH, TOOL_NAME.NOTIFY,
  TOOL_NAME.UPDATE_PLAN, TOOL_NAME.ASK_USER, TOOL_NAME.MESSAGE, TOOL_NAME.FLEET_STEER,
  TOOL_NAME.SCHEDULE, TOOL_NAME.TRIGGER_ADD, TOOL_NAME.TRIGGER_REMOVE, TOOL_NAME.REQUEST_ACCESS,
  TOOL_NAME.TASK_START, TOOL_NAME.TASK_INPUT, TOOL_NAME.TASK_CONTROL, TOOL_NAME.MANAGE_PROCESS,
  TOOL_NAME.GIT, TOOL_NAME.FILE_READ, TOOL_NAME.FILE_WRITE, TOOL_NAME.FILE_EDIT, TOOL_NAME.APPLY_PATCH,
  TOOL_NAME.IMAGE, TOOL_NAME.BROWSER, TOOL_NAME.BROWSER_OPEN, TOOL_NAME.PROPOSE_CHANGE,
  "define_subagent", "invoke_subagent", "send_message", "manage_subagents",
]);

type ToolDetailsProps = {
  card: ToolCopy; kind: ActivityKind; name: string; args: ToolArgs | undefined; argsText: string | undefined; outcome: ToolResult | undefined;
  state: CellState; fullOutput: ReactNode; toggleOutput: (() => void) | undefined;
};

function receiptBody({name, kind, args, outcome, state, card, fullOutput, toggleOutput}: ToolDetailsProps) {
  const status = CELL_COPY[state];
  const http = name === TOOL_NAME.HTTP_REQUEST ? httpReceipt(outcome) : undefined;
  const schedule = scheduleReceipt(name, outcome);
  const session = name === TOOL_NAME.MANAGE_PROCESS ? processStatus(outcome) : undefined;
  const web = state === CELL_STATE.SUCCEEDED && (name === TOOL_NAME.WEB_SEARCH || name === TOOL_NAME.WEB_FETCH) && outcome?.sources;
  const sourcesOnly = web && web.length > 0 && !(outcome.outputHead || outcome.outputTail || outcome.outputLineCount);
  const exit = name === TOOL_NAME.MANAGE_PROCESS ? outcome?.exitCode : undefined;
  const showOutcome = state !== CELL_STATE.SUCCEEDED;
  const structured = state === CELL_STATE.SUCCEEDED ? subagentOutput(name, outcome?.outputHead ?? outcome?.outputTail, args, outcome?.outputTail) : null;
  const plan = name === TOOL_NAME.UPDATE_PLAN && card.body.kind === TOOL_BODY.PLAN && card.body.steps.length > 0 && !showOutcome ? card.body : undefined;
  const shortenedPlan = plan && (
    isClipped(plan.explanation ?? "") ||
    plan.steps.some(({step}) => isClipped(step)) ||
    (outcome?.outputLineCount ?? 0) > plan.steps.length + Number(Boolean(plan.explanation))
  );
  const taskText = name === TOOL_NAME.TASK_INPUT ? stringArg(args, "text") : undefined;
  const compact = !showOutcome && compactResult(name, kind);
  let body: ReactNode = null;
  let copy: ReactNode = null;
  if (plan || structured) {
    body = <div className="space-y-xs font-sans">
      {structured}
      {fullOutput}
      {toggleOutput && (!plan || shortenedPlan) ? <InlineOutputToggle expanded={!!fullOutput} onToggle={toggleOutput} /> : null}
    </div>;
  } else if (schedule && state !== CELL_STATE.RUNNING) {
    body = <>
      <p className="font-sans wrap-anywhere">Next run <Time value={schedule.fireAt} format="compact" /></p>
      {fullOutput ?? <FleetPayloadDisclosure json={schedule.raw} label="Recorded output" />}
      {toggleOutput && (fullOutput || incompleteInput(args)) ? <InlineOutputToggle expanded={!!fullOutput} onToggle={toggleOutput} /> : null}
    </>;
  } else if (state !== CELL_STATE.RUNNING && !sourcesOnly) {
    const output = http?.output ?? withPrintedLines(name, outcome);
    const preview = outputPreview(output?.outputHead, output?.outputLineCount, output?.status, output?.outputTail);
    copy = compact || fullOutput ? null : <ToolPreviewCopy preview={preview} />;
    const inputClipped = args ? incompleteInput(args) : REQUIRES_INPUT.has(name);
    body = compact ? <CompactToolResult name={name} inputClipped={inputClipped} preview={preview} fullOutput={fullOutput} toggleOutput={toggleOutput} />
      : <><h4 className="sr-only">{state === CELL_STATE.FAILED ? "Error" : "Output"}</h4>
      <ToolCallBody preview={preview} inputClipped={inputClipped} fullOutput={fullOutput} toggleOutput={toggleOutput} /></>;
  }
  const footer = showOutcome || http || exit !== undefined ? <span className={cn("inline-flex items-center gap-sm", showOutcome && status.tone)} data-command-outcome="">
    {session?.status === "running" ? <span>Process running when recorded · session {session.id}</span> : showOutcome ? <>{status.icon}<span>{status.label}</span>{" "}
      {outcome?.exitCode !== undefined && outcome.exitCode !== 0 ? <span>(exit {outcome.exitCode})</span> : null}</> : null}
    {!showOutcome && exit !== undefined ? <span>exit {exit}</span> : null}
    {http ? <span>{http.status}</span> : null}
  </span> : null;
  return {web, plan, taskText, compact, body, copy, footer};
}

export function ToolCallDetails(props: ToolDetailsProps) {
  const {name, kind, args, argsText, state, card, fullOutput} = props;
  const {web, plan, taskText, compact, body, copy, footer} = receiptBody(props);
  const {Icon, weight} = receiptIcon(name, kind);
  if (compact) {
    const onlyServer = resourceList(name) && args && Object.keys(args).length === 1
      && typeof args.server === "string" && !!args.server && !isClipped(args.server) && !args.server.includes("\n");
    return <>
      {taskText && <FleetMarkdown external preserveBreaks>{taskText}</FleetMarkdown>}
      {body}
      {argsText === undefined || onlyServer ? null : <FleetPayloadDisclosure json={argsText} label="Recorded input" />}
    </>;
  }
  const recordedInput = argsText === undefined ? null : <FleetPayloadDisclosure json={argsText} label="Recorded input" />;
  if (name === TOOL_NAME.SCREENSHOT && state === CELL_STATE.SUCCEEDED) {
    return <ToolDisclosure label="Capture details">
      <div className="space-y-sm px-md pb-md text-label text-muted-foreground">
        <div className="flex items-center justify-between"><CallDuration running={false} />{copy}</div>
        {body}
        {recordedInput}
      </div>
    </ToolDisclosure>;
  }
  const title = receiptPanelTitle(name);
  return <><OutputPanel header={<><Icon size={16} weight={weight} aria-hidden="true" /><span title={name}>{title ?? `Action · ${name}`}{title && <span className="sr-only"> ({name})</span>}</span>
    {copy}</>} footer={footer}>
      <div className={cn("space-y-sm px-lg font-mono text-label text-muted-foreground", plan ? "leading-label has-[[data-tool-duration]]:pt-lg" : "py-lg leading-[1.65]")}>
        <CallDuration running={state === CELL_STATE.RUNNING} />
        {taskText ? <FleetMarkdown external preserveBreaks>{taskText}</FleetMarkdown> : null}
        {web && web.length > 0 ? <div className="font-sans" aria-label="Recorded web sources"><WebSources pages={web} /></div> : null}
        {plan && fullOutput ? null : <ToolCallInputPreview copy={card} />}
        {body}
      </div>
    </OutputPanel>
    {recordedInput}</>;
}

/** The native part clock only runs while its details are mounted. */
function CallDuration({running}: {running: boolean}) {
  const elapsedMs = useToolCallElapsed();
  if (elapsedMs === undefined) return null;
  return <p data-tool-duration="" aria-hidden={running || undefined} className="font-sans text-label tabular-nums text-muted-foreground">
    {running ? "Elapsed" : "Duration"} {formatMs(elapsedMs)}
  </p>;
}
