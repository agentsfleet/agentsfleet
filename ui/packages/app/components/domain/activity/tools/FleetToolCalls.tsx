"use client";

import { OverflowLabel, panOverflowLabel } from "@/components/shared/OverflowLabel";
import type { ReactNode } from "react";
import type { ToolActivity } from "./presentation/tool-call-activity";
import { Accordion, AccordionContent, AccordionItem, AccordionTrigger, List, cn } from "@agentsfleet/design-system";
import { toolActivityLabel } from "./presentation/tool-call-activity";
import { CheckCircleIcon } from "@phosphor-icons/react/ssr";
import { CELL_STATE } from "./copy/tool-call-copy";
import { ACTIVITY_ICONS, CELL_COPY, TRIGGER_CLASS } from "./presentation/tool-call-presentation";

export const TOOL_CALLS_LABEL = "Tool activity";
const COMMANDS = "commands";

/** Adjacent calls share one compact disclosure; each keeps its own identity. */
export function ToolCallList({children, activity}: {children: ReactNode; activity: ToolActivity}) {
  const running = activity.state === CELL_STATE.RUNNING;
  const Icon = activity.state === CELL_STATE.SUCCEEDED ? CheckCircleIcon : ACTIVITY_ICONS[activity.kind];
  const label = [activity.label, activity.target].filter(Boolean).join(" ");
  return <Accordion type="single" collapsible className="my-5 border-y border-border-subtle">
    <AccordionItem data-activity-group="" value={COMMANDS} className="border-0">
      <AccordionTrigger onKeyDown={panOverflowLabel} className={cn(TRIGGER_CLASS, "min-h-11 gap-md px-0 py-lg sm:min-h-11")} aria-label={`${TOOL_CALLS_LABEL}: ${label}`}>
        <span aria-hidden="true" className={cn("inline-flex size-4 shrink-0 items-center justify-center", running ? "text-muted-foreground" : CELL_COPY[activity.state].tone)}><Icon className="size-4 shrink-0" /></span>
        <OverflowLabel className="flex-1 text-left" role={running ? "status" : undefined}>
          <span data-chat-loading={running}>{toolActivityLabel(activity)}</span>
        </OverflowLabel>
      </AccordionTrigger>
      <AccordionContent className="pb-0"><List variant="plain" aria-label={TOOL_CALLS_LABEL} className="flex flex-col gap-xs space-y-0 sm:gap-0">{children}</List></AccordionContent>
    </AccordionItem>
  </Accordion>;
}
