"use client";

import { Accordion, AccordionContent, AccordionItem, AccordionTrigger } from "@agentsfleet/design-system";
import { WarningCircleIcon } from "@phosphor-icons/react/ssr";
import { SAVING_AGAIN, saveWarning, type SaveNotice } from "@/lib/turns/save-activity";
import { useFleetLinkedWork } from "../../tasks/FleetTaskProvider";
import { confirmed } from "../../tasks/use-task-read";

export function SaveNoticeElement({refusal, resumed}: SaveNotice) {
  const read = useFleetLinkedWork()?.read;
  const tasks = read ? confirmed(read.resource)?.items : undefined;
  const taskName = tasks?.find(task => task.id === refusal.durable_task_id)?.title;
  const warning = saveWarning(refusal, taskName);

  return <div data-role="system" data-compact="true" className="min-w-0 py-md text-conversation leading-conversation">
    {resumed ? <Accordion type="single" collapsible>
      <AccordionItem value="save-notice" className="border-0">
        <AccordionTrigger className="min-h-11 w-fit gap-md px-0 py-xs font-normal text-text-subtle hover:no-underline summary:min-h-9">
          {SAVING_AGAIN}
        </AccordionTrigger>
        <AccordionContent><p className="wrap-anywhere text-attention">{warning}</p></AccordionContent>
      </AccordionItem>
    </Accordion> : <output className="flex items-start gap-md">
      <WarningCircleIcon size={16} className="mt-xs shrink-0 text-attention" aria-hidden="true" />
      <span className="min-w-0 wrap-anywhere text-muted-foreground">{warning}</span>
    </output>}
  </div>;
}
