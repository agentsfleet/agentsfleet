import type { ToolResult } from "../replies/fleetReplyMessage";
import type { CellState } from "./copy/tool-call-copy";
import { useToolCallElapsed } from "@assistant-ui/react";
import { formatMs } from "@/lib/utils";
import type { ReactNode } from "react";
import type { ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import { CopyButton, OutputPanel, cn } from "@agentsfleet/design-system";
import { ToolCallBody } from "./FleetToolCallBody";
import { ToolCallInputPreview } from "./FleetToolInputElements";
import { CELL_STATE } from "./copy/tool-call-copy";
import { TOOL_BODY, TOOL_NAME, type ToolCopy } from "./presentation/tool-call-shape";
import type { ActivityKind } from "./presentation/tool-catalog-activity";
import { CELL_COPY, receiptIcon } from "./presentation/tool-call-presentation";
import { WebSources } from "../../conversation/summary/RunResources";
import { httpReceipt, sessionReceipt, scheduleReceipt } from "./presentation/tool-receipts";
import { subagentOutput } from "./SubagentOutput";
import { FleetPayloadDisclosure } from "../messages/FleetPayloadDisclosure";
import { InlineOutputToggle } from "@/components/domain/shared/chat/InlineOutputToggle";
import { clipMarked, mayBeClipped, stringArg } from "./presentation/tool-call-text";

export function ToolCallDetails({name, kind, args, argsText, outcome, state, card, fullOutput, toggleOutput}: {
  card: ToolCopy; kind: ActivityKind; name: string; args: ToolArgs | undefined; argsText: string | undefined; outcome: ToolResult | undefined;
  state: CellState; fullOutput: ReactNode; toggleOutput: (() => void) | undefined;
}) {
  const status = CELL_COPY[state];
  const {Icon, weight} = receiptIcon(name, kind);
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
  const footer = showOutcome || http || exit !== undefined ? <span className={cn("inline-flex items-center gap-sm", showOutcome && status.tone)} data-command-outcome="">
    {session ? <span>Process running when recorded · session {session.id}</span> : showOutcome ? <>{status.icon}<span>{status.label}</span>{" "}
      {outcome?.exitCode !== undefined && outcome.exitCode !== 0 ? <span>(exit {outcome.exitCode})</span> : null}</> : null}
    {!showOutcome && exit !== undefined ? <span>exit {exit}</span> : null}
    {http ? <span>{http.status}</span> : null}
  </span> : null;
  const title = PANEL_TITLES.get(name) ?? (name.startsWith("mcp__") ? "Result" : undefined);
  const savedOutput = (http?.output ?? session?.output ?? outcome)?.outputHead;
  return <><OutputPanel header={<><Icon size={16} weight={weight} aria-hidden="true" /><span title={name}>{title ?? `Action · ${name}`}{title && <span className="sr-only"> ({name})</span>}</span>
    {savedOutput && !plan && !structured && !schedule ? <CopyButton value={savedOutput} label="Copy saved output" /> : null}</>} footer={footer}>
      <div className={cn("space-y-sm px-lg font-mono text-label text-muted-foreground", plan ? "leading-label" : "py-lg leading-[1.65]")}>
        <CallDuration running={state === CELL_STATE.RUNNING} />
        {taskText ? <p className="font-sans whitespace-pre-wrap wrap-anywhere">{clipMarked(taskText)}</p> : null}
        {web && web.length > 0 ? <div className="font-sans" aria-label="Recorded web sources"><WebSources pages={web} /></div> : null}
        {plan && fullOutput ? null : <ToolCallInputPreview copy={card} />}
        {body}
      </div>
    </OutputPanel>
    {argsText === undefined ? null : <FleetPayloadDisclosure json={argsText} label="Recorded input" />}</>;
}


const PANEL_TITLES = new Map<string, string>([
  [TOOL_NAME.HTTP_REQUEST, "Response"], [TOOL_NAME.UPDATE_PLAN, "Plan"], [TOOL_NAME.REQUEST_ACCESS, "Access request"],
  [TOOL_NAME.ASK_USER, "Question"], [TOOL_NAME.FILE_READ, "File result"], [TOOL_NAME.FILE_WRITE, "File result"],
  [TOOL_NAME.FILE_EDIT, "File result"], [TOOL_NAME.APPLY_PATCH, "File result"], [TOOL_NAME.GIT, "Command output"],
  [TOOL_NAME.WRITE_STDIN, "Command output"], [TOOL_NAME.WAIT_AGENT, "Subagent result"], [TOOL_NAME.PROPOSE_CHANGE, "Publication"],
  [TOOL_NAME.SCREENSHOT, "Browser screenshot"], [TOOL_NAME.IMAGE, "Image"], [TOOL_NAME.WEB_FETCH, "Page"],
  [TOOL_NAME.BROWSER, "Page"], [TOOL_NAME.BROWSER_OPEN, "Result"], [TOOL_NAME.WEB_SEARCH, "Result"],
  [TOOL_NAME.SCHEDULE, "Schedule or trigger"], [TOOL_NAME.CRON_ADD, "Schedule or trigger"], [TOOL_NAME.CRON_LIST, "Schedule or trigger"],
  [TOOL_NAME.CRON_UPDATE, "Schedule or trigger"], [TOOL_NAME.CRON_RUN, "Schedule or trigger"], [TOOL_NAME.CRON_RUNS, "Schedule or trigger"],
  [TOOL_NAME.CRON_REMOVE, "Schedule or trigger"], [TOOL_NAME.TRIGGER_ADD, "Trigger"], [TOOL_NAME.TRIGGER_REMOVE, "Trigger"],
  [TOOL_NAME.TRIGGER_LIST, "Triggers"], [TOOL_NAME.MESSAGE, "Message or activity"], [TOOL_NAME.FLEET_STEER, "Message or activity"],
  [TOOL_NAME.FLEET_ACTIVITY, "Fleet activity"], [TOOL_NAME.NOTIFY, "Notification"], [TOOL_NAME.SPAWN_AGENT, "Subagent result"],
  [TOOL_NAME.SEND_INPUT, "Subagent result"], [TOOL_NAME.FOLLOWUP_TASK, "Subagent result"], [TOOL_NAME.LIST_AGENTS, "Subagent result"],
  [TOOL_NAME.INTERRUPT_AGENT, "Subagent result"], [TOOL_NAME.CLOSE_AGENT, "Subagent result"], [TOOL_NAME.TASK_START, "Task result"],
  [TOOL_NAME.TASK_INPUT, "Task result"], [TOOL_NAME.TASK_CONTROL, "Task result"], [TOOL_NAME.LS, "Result"],
  [TOOL_NAME.FIND, "Files"], [TOOL_NAME.GREP, "Matches"], [TOOL_NAME.CURRENT_TIME, "Time"], [TOOL_NAME.SLEEP, "Wait"],
  [TOOL_NAME.TOOL_SEARCH, "Result"], [TOOL_NAME.LIST_MCP_RESOURCES, "Result"], [TOOL_NAME.LIST_MCP_RESOURCE_TEMPLATES, "Result"],
  [TOOL_NAME.READ_MCP_RESOURCE, "Result"],
]);

/** The native part clock only runs while its details are mounted. */
function CallDuration({running}: {running: boolean}) {
  const elapsedMs = useToolCallElapsed();
  if (elapsedMs === undefined) return null;
  return <p data-tool-duration="" aria-hidden={running || undefined} className="font-sans text-label tabular-nums text-muted-foreground">
    {running ? "Elapsed" : "Duration"} {formatMs(elapsedMs)}
  </p>;
}
