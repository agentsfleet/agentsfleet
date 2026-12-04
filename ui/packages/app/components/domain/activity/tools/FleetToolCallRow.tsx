import type { FileChange, ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import { lazy, memo, Suspense, useMemo, useState } from "react";
import { Accordion, AccordionContent, AccordionItem, AccordionTrigger, ListItem, Spinner, cn } from "@agentsfleet/design-system";
import { useFleetScope } from "../../conversation/stream/FleetScope";
import { readToolResult } from "../replies/fleetReplyMessage";
import { CELL_STATE, cellDiff, toolCopy } from "./copy/tool-call-copy";
import { ToolCallHeader } from "./FleetToolCallHeader";
import { ToolCallDetails } from "./FleetToolCallDetails";
import { TRIGGER_CLASS } from "./presentation/tool-call-presentation";
import { ARGS_NOT_RECORDED, TOOL_BODY, TOOL_NAME } from "./presentation/tool-call-shape";
import { ChangedFiles, DiffRows, changeTotals } from "./FleetToolCallBody";
import { recordedToolState } from "./presentation/tool-call-activity";
import { recordedPatchTotals } from "../../conversation/summary/recorded-patch-changes";
import { FleetCommandResult } from "./FleetCommandResult";

const COMMAND = "command";
const CARD_TOOLS: ReadonlySet<string> = new Set([
  TOOL_NAME.EXEC_COMMAND, TOOL_NAME.SHELL, TOOL_NAME.FILE_EDIT, TOOL_NAME.APPLY_PATCH,
]);
const NO_CHANGES: readonly FileChange[] = [];
const FleetToolOutput = lazy(() => import("./FleetToolOutput").then(module => ({default: module.FleetToolOutput})));
const FULL_OUTPUT_LOADING = <Spinner className="gap-xs px-lg py-sm" label="Loading full output…" aria-busy={false} />;

export type ToolCallRowProps = {
  name: string;
  args: ToolArgs;
  argsText: string;
  result: unknown;
  running: boolean;
  settled: boolean;
  turnId: string;
};

export const ToolCallRow = memo(function ToolCallRow({name, args, argsText, result, running, settled, turnId}: ToolCallRowProps) {
  const named = Object.keys(args).length > 0 ? args : undefined;
  const outcome = readToolResult(result);
  const command = name === TOOL_NAME.EXEC_COMMAND || name === TOOL_NAME.SHELL;
  const state = recordedToolState(name, outcome, running);
  const changes = outcome?.changes ?? NO_CHANGES;
  const card = useMemo(() => CARD_TOOLS.has(name) ? toolCopy(name, named, changes) : undefined, [name, named, changes]);
  // Recorded changes name an edit's files and counts; until there are some, the cell shows the lines it asked for.
  const rows = useMemo(() => CARD_TOOLS.has(name) ? cellDiff(name, named) : null, [name, named]);
  const [shown, setShown] = useState(false);
  const scope = useFleetScope();
  const callId = outcome?.callId;
  const canShowAll = scope !== null && callId !== undefined && settled;
  if (shown && !canShowAll) setShown(false);
  const toggleOutput = canShowAll ? () => setShown(value => !value) : undefined;
  const fullOutput = shown && canShowAll
    ? <Suspense fallback={FULL_OUTPUT_LOADING}><FleetToolOutput scope={scope} turnId={turnId} callId={callId}
      name={name} outcome={outcome} embedded={command} /></Suspense> : null;
  const commandBody = card?.body.kind === TOOL_BODY.COMMAND ? card.body : undefined;
  const confirmed = state === CELL_STATE.SUCCEEDED;
  const counts = !confirmed ? undefined : changes.length > 0 ? changeTotals(changes)
    : name === TOOL_NAME.APPLY_PATCH ? recordedPatchTotals({args, ...outcome}) : undefined;
  const showSuccess = command && confirmed;
  const details = <ToolCallDetails name={name} args={named} argsText={named === undefined ? undefined : argsText}
    outcome={outcome} state={state} card={card} command={command}
    fullOutput={command ? null : fullOutput} toggleOutput={command ? undefined : toggleOutput} />;
  return <ListItem data-tool={name} data-done={outcome !== undefined || undefined} data-state={state}
    className="flex min-w-0 flex-col gap-xs text-body-sm text-muted-foreground">
    <Accordion type="single" collapsible onValueChange={value => {if (value !== COMMAND) setShown(false);}}>
      <AccordionItem value={COMMAND} className="border-0">
        <AccordionTrigger className={cn(TRIGGER_CLASS, (counts || showSuccess) && "[&>svg:last-child]:ml-0")}>
          <ToolCallHeader name={name} args={named} state={state} />
          {counts ? <span className="ml-auto shrink-0 font-mono text-label tabular-nums" title={name === TOOL_NAME.APPLY_PATCH ? "Recorded patch totals" : "Recorded edit totals"} aria-label={`${counts.added} ${counts.added === 1 ? "addition" : "additions"}, ${counts.removed} ${counts.removed === 1 ? "deletion" : "deletions"}`}>
            <span className="text-success">+{counts.added}</span>{" "}<span className="text-destructive">−{counts.removed}</span>
          </span> : null}
          {showSuccess ? <span className="ml-auto text-label text-success" aria-hidden="true">Succeeded</span> : null}
        </AccordionTrigger>
        <AccordionContent className="space-y-sm px-md pb-md pt-xs">
          {command ? <FleetCommandResult command={commandBody ? [card?.target, ...commandBody.rail].join("\n") : ""}
            commandLinesHidden={commandBody?.hiddenLines ?? 0} outcome={outcome} state={state}
            fullOutput={fullOutput} toggleOutput={toggleOutput} /> : null}
          {card?.body.kind === TOOL_BODY.CHANGES ? <ChangedFiles changes={card.body.changes} />
            : rows ? <DiffRows rows={rows} changes={changes} filename={card?.target} confirmed={confirmed} /> : null}
          {!command ? details : named === undefined ? <p className="text-label text-muted-foreground">{ARGS_NOT_RECORDED}</p> : <details className="text-label">
            <summary className="cursor-pointer py-sm">Input</summary>
            {details}
          </details>}
        </AccordionContent>
      </AccordionItem>
    </Accordion>
  </ListItem>;
});
