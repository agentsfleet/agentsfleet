import type { ReactNode } from "react";
import type { Icon } from "@phosphor-icons/react";
import { ArrowUpRightIcon } from "@phosphor-icons/react/ssr";
import { cn } from "@agentsfleet/design-system";
import { OverflowLabel, panOverflowLabel } from "@/components/shared/OverflowLabel";
import { SUMMARY_ICON, SUMMARY_ROW } from "./summary-row";

type Row = {
  icon: Icon;
  children: ReactNode;
  title?: string;
  trailing?: ReactNode;
  labelClassName?: string;
  announcement?: "status" | "alert";
};

const ACTION = `${SUMMARY_ROW} rounded-chip py-sm font-medium focus-visible:outline-2 focus-visible:outline-ring`;

/** The icon and trailing action keep their widths. Only the label can pan. */
export function SummaryRowContent({icon: Glyph, children, title, trailing, announcement, labelClassName}: Row) {
  return <>
    <Glyph aria-hidden="true" className="summary-leading size-4 shrink-0" />
    <OverflowLabel className={cn("min-w-0 flex-1", labelClassName)} role={announcement} title={title}>{children}</OverflowLabel>
    {trailing}
  </>;
}

export function SummaryLink({href, accessibleName, ...row}: Row & {href: string; accessibleName?: string}) {
  return <a href={href} target="_blank" rel="noopener noreferrer" aria-label={accessibleName}
    onKeyDown={panOverflowLabel} className={ACTION}>
    <SummaryRowContent {...row} />
    <ArrowUpRightIcon className={SUMMARY_ICON} aria-hidden="true" />
  </a>;
}

export function SummaryTrigger(row: Row) {
  return <summary onKeyDown={panOverflowLabel} className={`${ACTION} cursor-pointer list-none [&::-webkit-details-marker]:hidden`}>
    <SummaryRowContent {...row} />
  </summary>;
}

export function SummaryValue({children, loading}: {children: ReactNode; loading?: boolean}) {
  return <p data-chat-loading={loading} className={`${SUMMARY_ROW} text-muted-foreground`}>{children}</p>;
}
