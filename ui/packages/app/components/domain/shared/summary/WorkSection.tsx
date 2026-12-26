import { use, type ReactNode } from "react";
import { Badge, Section, cn } from "@agentsfleet/design-system";
import { CurrentWorkSummaryContext } from "./FleetWorkSidebar";

export function WorkSection({title, heading = title, children, count, tone, id, className, action}: {id?: string; title: string; heading?: string; children: ReactNode; count?: number; tone?: "attention" | "failure"; className?: string; action?: ReactNode}) {
  const currentWork = use(CurrentWorkSummaryContext);
  const titleClass = cn("flex items-center justify-between gap-md",
    currentWork ? "text-label leading-label font-semibold" : "text-eyebrow leading-eyebrow font-medium",
    tone === "failure" ? "text-fleet-failure" : tone === "attention" ? "text-attention" : "text-text-dim");
  const titleContent = <>
    {heading}
    {count === undefined ? null : <Badge asChild className="min-w-5.5 justify-center rounded-[9px]! border-0 bg-muted px-sm py-0 text-eyebrow font-semibold leading-eyebrow tabular-nums text-current"><span>{count}</span></Badge>}
  </>;
  return <Section id={id} aria-label={title} variant="divided" className={cn(
    currentWork ? "work-section border-[var(--horizon-line)] pt-md first:border-0 first:pt-0 pb-sm" : "space-y-md pt-md first:border-0 first:pt-0", className)}>
    {action
      ? <div className="flex items-center justify-between gap-md"><h2 className={titleClass}>{titleContent}</h2>{action}</div>
      : <h2 className={cn(titleClass, currentWork && "mb-sm")}>{titleContent}</h2>}
    {children}
  </Section>;
}

