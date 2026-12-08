import { use, type ReactNode } from "react";
import { Badge, Section, cn } from "@agentsfleet/design-system";
import { CurrentWorkSummaryContext } from "./FleetWorkSidebar";

export function WorkSection({title, children, count, attention = false, id, className}: {id?: string; title: string; children: ReactNode; count?: number; attention?: boolean; className?: string}) {
  const currentWork = use(CurrentWorkSummaryContext);
  return <Section id={id} aria-label={title} variant="divided" className={cn(
    currentWork ? "border-border-subtle pt-sm first-of-type:border-0 first-of-type:pt-0 not-last:pb-sm" : "space-y-md pt-md first:border-0 first:pt-0", className)}>
    <h2 className={cn("flex items-center justify-between gap-md",
      currentWork ? "mb-sm text-label leading-label font-semibold" : "text-eyebrow leading-eyebrow font-medium",
      attention ? "text-warning" : "text-text-dim")}>
      {title}
      {count === undefined ? null : <Badge asChild className="min-w-5.5 justify-center rounded-[9px] border-0 bg-muted px-sm py-0 text-eyebrow font-semibold leading-eyebrow text-current"><span>{count}</span></Badge>}
    </h2>
    {children}
  </Section>;
}

