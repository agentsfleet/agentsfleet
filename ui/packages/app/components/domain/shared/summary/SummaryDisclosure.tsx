import type { ReactNode } from "react";
import type { Icon } from "@phosphor-icons/react";
import { CaretRightIcon, WarningCircleIcon } from "@phosphor-icons/react/ssr";
import { SUMMARY_ICON } from "./summary-row";
import { SummaryTrigger } from "./SummaryRow";

type Props = {label: string; icon?: Icon; tone: "neutral" | "attention" | "failure"; announcement?: "status" | "alert"; children: ReactNode};

/** Keep the recorded explanation and its recovery action together when opened. */
export function SummaryDisclosure({label, icon: StatusIcon = WarningCircleIcon, tone, announcement = "status", children}: Props) {
  return <details className="group/notice min-w-0" data-tone={tone}>
    <SummaryTrigger icon={StatusIcon} title={label} announcement={announcement} trailing={
      <CaretRightIcon className={`${SUMMARY_ICON} group-open/notice:rotate-90`} aria-hidden="true" />
    }>{label}</SummaryTrigger>
    <div className="space-y-sm pb-md pl-6 text-eyebrow leading-eyebrow text-muted-foreground wrap-anywhere">{children}</div>
  </details>;
}
