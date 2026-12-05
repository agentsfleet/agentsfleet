import { panOverflowLabel } from "@/components/shared/OverflowLabel";
import type { ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import { memo, useState } from "react";
import { Accordion, AccordionContent, AccordionItem, AccordionTrigger, ListItem, cn } from "@agentsfleet/design-system";
import { readToolResult } from "../replies/fleetReplyMessage";
import { CELL_STATE } from "./copy/tool-call-copy";
import { ToolCallHeader } from "./FleetToolCallHeader";
import { ToolCallContent } from "./FleetToolCallContent";
import { TRIGGER_CLASS } from "./presentation/tool-call-presentation";
import { TOOL_NAME } from "./presentation/tool-call-shape";
import { changeTotals } from "./FleetToolCallBody";
import { recordedToolState } from "./presentation/tool-call-activity";
import { recordedSessionId } from "./presentation/tool-receipts";
import { recordedPatchTotals } from "../../conversation/summary/recorded-patch-changes";

const CALL = "call";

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
  const [open, setOpen] = useState("");
  const named = Object.keys(args).length > 0 ? args : undefined;
  const outcome = readToolResult(result);
  const state = recordedToolState(name, outcome, running);
  const sessionOpen = name === TOOL_NAME.EXEC_COMMAND && state === CELL_STATE.SETTLED && recordedSessionId(outcome) !== undefined;
  const changes = outcome?.changes;
  const counts = state !== CELL_STATE.SUCCEEDED ? undefined : changes?.length ? changeTotals(changes)
    : name === TOOL_NAME.APPLY_PATCH ? recordedPatchTotals({...outcome}) : undefined;
  return <ListItem data-tool={name} data-done={outcome !== undefined || undefined} data-state={state}
    className="flex min-w-0 flex-col gap-xs text-body-sm text-muted-foreground">
    <Accordion type="single" collapsible value={open} onValueChange={setOpen}>
      <AccordionItem value={CALL} className="border-0">
        <AccordionTrigger onKeyDown={panOverflowLabel} className={cn(TRIGGER_CLASS, counts && "[&>svg:last-child]:ml-0")}>
          <ToolCallHeader name={name} args={named} state={state} expanded={open === CALL} sessionOpen={sessionOpen} />
          {counts ? <span className="ml-auto shrink-0 font-mono text-label tabular-nums" title={name === TOOL_NAME.APPLY_PATCH ? "Recorded patch totals" : "Recorded edit totals"} aria-label={`${counts.added} ${counts.added === 1 ? "addition" : "additions"}, ${counts.removed} ${counts.removed === 1 ? "deletion" : "deletions"}`}>
            <span className="text-success">+{counts.added}</span>{" "}<span className="text-destructive">−{counts.removed}</span>
          </span> : null}
        </AccordionTrigger>
        <AccordionContent className="space-y-sm px-md pb-md pt-xs">
          {open === CALL ? <ToolCallContent name={name} args={named} argsText={argsText} outcome={outcome} state={state}
            settled={settled} turnId={turnId} /> : null}
        </AccordionContent>
      </AccordionItem>
    </Accordion>
  </ListItem>;
});
