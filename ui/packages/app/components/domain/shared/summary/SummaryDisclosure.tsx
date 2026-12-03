import type { ReactNode } from "react";
import type { Icon } from "@phosphor-icons/react";
import { CaretRightIcon, WarningCircleIcon } from "@phosphor-icons/react/ssr";
import { SUMMARY_ICON, SUMMARY_ROW } from "./summary-row";
import { OverflowLabel, panOverflowLabel } from "@/components/shared/OverflowLabel";

type Props = {label: string; icon?: Icon; announcement?: "status" | "alert"; children: ReactNode};

/** Keep the recorded explanation and its recovery action together when opened. */
export function SummaryDisclosure({label, icon: StatusIcon = WarningCircleIcon, announcement = "status", children}: Props) {
  return <details className="group/notice min-w-0">
    <summary onKeyDown={panOverflowLabel} className={`${SUMMARY_ROW} min-h-9 cursor-pointer list-none rounded-chip py-sm text-label leading-label focus-visible:outline-2 focus-visible:outline-ring pointer-coarse:min-h-11 [&::-webkit-details-marker]:hidden`}>
      <StatusIcon className={SUMMARY_ICON} aria-hidden="true" />
      <OverflowLabel role={announcement} className="flex-1 font-medium" title={label}>{label}</OverflowLabel>
      <CaretRightIcon className={`${SUMMARY_ICON} group-open/notice:rotate-90`} aria-hidden="true" />
    </summary>
    <div className="space-y-sm pb-md pl-6 text-eyebrow leading-eyebrow text-muted-foreground wrap-anywhere">{children}</div>
  </details>;
}
