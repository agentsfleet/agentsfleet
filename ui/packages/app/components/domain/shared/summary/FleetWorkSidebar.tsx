"use client";

import { createContext, use, type ReactNode } from "react";
import { Card, cn } from "@agentsfleet/design-system";

/** Presentation slot only; task readers and action owners remain unchanged. */
export const FleetSummaryContext = createContext<ReactNode>(null);
export const CurrentWorkSummaryContext = createContext(false);

/** One mounted reader across breakpoints, inside the native thread viewport. */
export function FleetWorkSidebar({children, hidden, id}: {children: ReactNode; hidden?: boolean; id?: string}) {
  const currentWork = use(CurrentWorkSummaryContext);
  if (!children) return null;
  return <Card asChild className={cn("fleet-summary -order-1 m-lg min-h-0 max-h-none shrink-0 overflow-visible rounded-lg p-xl hover:border-border",
    "summary:sticky summary:top-2xl summary:order-none summary:col-start-2 summary:row-start-1 summary:row-span-2 summary:mx-0 summary:my-2xl summary:max-h-[calc(100dvh_-_8rem)] summary:w-[var(--summary-width)] summary:self-start summary:overflow-y-auto",
    currentWork && "summary:mb-md summary:max-h-[calc(100cqh_-_var(--sp-2xl)_-_var(--sp-md))] summary:p-lg summary-medium:p-5")}>
    <aside aria-label="Summary" id={id} hidden={hidden} tabIndex={-1}>
      {children}
    </aside>
  </Card>;
}

export function FleetConversationLayout({children, work, className}: {children: ReactNode; work?: ReactNode; className?: string}) {
  return <FleetSummaryContext value={work}>
    <CurrentWorkSummaryContext value>
      <div className={cn("fleet-conversation-layout relative flex min-h-0 flex-1 flex-col", className)} data-testid="fleet-conversation-layout">{children}</div>
    </CurrentWorkSummaryContext>
  </FleetSummaryContext>;
}
