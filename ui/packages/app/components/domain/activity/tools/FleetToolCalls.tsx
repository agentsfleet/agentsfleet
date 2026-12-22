"use client";

import type { ReactNode } from "react";
import type { GroupActivity } from "./presentation/tool-call-activity";
import { OverflowLabel, panOverflowLabel } from "@/components/shared/OverflowLabel";
import { Accordion, AccordionContent, AccordionItem, AccordionTrigger, List, cn } from "@agentsfleet/design-system";
import { toolActivityLabel } from "./presentation/tool-call-activity";
import { CheckCircleIcon, WarningIcon } from "@phosphor-icons/react/ssr";
import { CELL_STATE, type CellState } from "./copy/tool-call-copy";
import { ACTIVITY_ICONS, CELL_COPY, TRIGGER_CLASS } from "./presentation/tool-call-presentation";

export const TOOL_CALLS_LABEL = "Tool activity";
const COMMANDS = "commands";
const OUTCOME_ICONS: Partial<Record<CellState, typeof CheckCircleIcon>> = { [CELL_STATE.SUCCEEDED]: CheckCircleIcon, [CELL_STATE.FAILED]: WarningIcon };

/** Adjacent calls share one compact disclosure; each keeps its own identity. */
export function ToolCallList({children, activity, step, paused}: {children: ReactNode; activity: GroupActivity; step?: string; paused?: boolean}) {
  const held = paused && activity.state === CELL_STATE.RUNNING;
  const running = !held && activity.state === CELL_STATE.RUNNING;
  const adverse = activity.state === CELL_STATE.FAILED || activity.state === CELL_STATE.INTERRUPTED || activity.state === CELL_STATE.ATTENTION;
  const outcomeIcon = OUTCOME_ICONS[activity.state];
  const Icon = outcomeIcon ?? ACTIVITY_ICONS[activity.kind];
  // A filled check is a clean run; an outlined one succeeded after a retry.
  const weight = !outcomeIcon ? "regular" : activity.recoveredCalls ? "bold" : "fill";
  const heading = held ? "Last confirmed tool activity" : running && step ? step : toolActivityLabel(activity);
  const label = adverse ? heading : [heading, activity.target].filter(Boolean).join(" ");
  return <Accordion type="single" collapsible className="my-5 border-y border-border-subtle">
    <AccordionItem data-activity-group="" value={COMMANDS} className="border-0">
      <AccordionTrigger onKeyDown={panOverflowLabel} className={cn(TRIGGER_CLASS, "min-h-11 gap-md px-0 py-lg font-activity-group text-muted-foreground summary:min-h-11 [&>svg:last-child]:size-4")} aria-label={`${TOOL_CALLS_LABEL}: ${label}`}>
        <span aria-hidden="true" className={cn("inline-flex size-4 shrink-0 items-center justify-center", CELL_COPY[activity.state].tone)}><Icon weight={weight} className="size-full" /></span>
        <OverflowLabel className="flex-1 text-left" role={running ? "status" : undefined}>
          <span className={adverse ? CELL_COPY[activity.state].tone : undefined} data-chat-loading={running}>{heading}</span>
        </OverflowLabel>
      </AccordionTrigger>
      {(running || held) && activity.target && <small className="fleet-live-target">{activity.target}</small>}
      <AccordionContent className="pb-0"><List variant="plain" aria-label={TOOL_CALLS_LABEL} className="flex flex-col gap-xs space-y-0 summary:gap-0">{children}</List></AccordionContent>
    </AccordionItem>
  </Accordion>;
}
