"use client";

import type { ReactNode } from "react";
import { useId, useRef, useState } from "react";
import { ClockClockwiseIcon, WarningCircleIcon } from "@phosphor-icons/react/ssr";
import { Accordion, AccordionContent, AccordionItem, AccordionTrigger, Alert, Button, cn } from "@agentsfleet/design-system";

/** Setup and saved-fleet failures use the same quiet, actionable message. */
export function ChatFailure({title, description, details, context, onRetry, disabled}: {
  title: string; description: string; details?: ReactNode;
  context?: {guidance?: string};
  onRetry?: () => void | Promise<void>; disabled?: boolean;
}) {
  const titleId = useId();
  const [retrying, setRetrying] = useState(false);
  const [retryError, setRetryError] = useState(false);
  const pending = useRef(false);
  const retry = async (send: () => void | Promise<void>): Promise<void> => {
    if (pending.current) return;
    pending.current = true;
    setRetryError(false);
    setRetrying(true);
    try { await send(); } catch { setRetryError(true); }
    finally { pending.current = false; setRetrying(false); }
  };
  const warning = <WarningCircleIcon className={cn("size-3.5 shrink-0 text-fleet-failure", !context && "self-baseline sm:self-center")} aria-hidden="true" />;
  const retryControl = onRetry ? <Button variant="link" size="sm" className={cn("col-start-2 w-fit shrink-0 px-sm text-primary pointer-coarse:min-h-11", context ? "min-h-9" : "min-h-8")}
        disabled={disabled || retrying} onClick={() => {void retry(onRetry);}}>
        <ClockClockwiseIcon size={16} aria-hidden="true" />{retrying ? "Trying again…" : context ? "Retry request" : "Try again"}
      </Button> : null;
  return <Alert variant="destructive" aria-labelledby={titleId} className={cn("block border-0 bg-transparent p-0 text-label text-muted-foreground", !context && "mt-md mb-5")}>
    {context ? <>
      <h2 id={titleId} className="mb-1 wrap-anywhere text-conversation leading-conversation font-section text-foreground">{title}</h2>
      <p className="mb-1 wrap-anywhere text-conversation leading-conversation">{description}</p>
      {context.guidance && <p className="mb-1 text-conversation leading-conversation">{context.guidance}</p>}
      {retryControl && <div className="flex items-center gap-sm">{warning}{retryControl}</div>}
    </> : <>
      <span id={titleId} className="sr-only">{title}</span>
      <div className="grid grid-cols-[auto_minmax(0,1fr)] items-baseline gap-x-lg gap-y-sm sm:flex sm:items-center">
        {warning}
        <span className="min-w-0 wrap-anywhere text-fleet-failure leading-label">{description}</span>
        {retryControl}
      </div>
    </>}
      {details ? <Accordion type="single" collapsible className="min-w-0">
        <AccordionItem value="details" className="border-0">
          <AccordionTrigger className={cn("flex-none justify-start gap-sm py-0 leading-conversation font-normal text-muted-foreground pointer-coarse:min-h-11 [&>svg]:order-first [&>svg]:ml-0 [&>svg]:size-3 [&>svg]:-rotate-90 [&[data-state=open]>svg]:rotate-0",
            context ? "min-h-9 w-full text-label" : "w-fit text-eyebrow")}>{context ? "Technical details" : "View details"}</AccordionTrigger>
          <AccordionContent className="break-words pt-sm text-label text-muted-foreground">{details}</AccordionContent>
        </AccordionItem>
      </Accordion> : null}
    {retryError ? <p className="text-label text-fleet-failure">Couldn’t retry this request. Try again.</p> : null}
  </Alert>;
}
