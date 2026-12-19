import type { ReactNode } from "react";
import { CaretDownIcon } from "@phosphor-icons/react/ssr";

/** Keep secondary disclosures keyboard-native with the same trailing caret as tool rows. */
export function ToolDisclosure({label, children}: {label: string; children: ReactNode}) {
  return <details className="group/tool-detail min-w-0 text-label">
    <summary className="flex min-h-11 w-full cursor-pointer list-none items-center justify-between gap-md rounded-sm p-md font-medium text-muted-foreground hover:text-foreground sm:min-h-9 pointer-coarse:min-h-11 [&::-webkit-details-marker]:hidden">
      {label}
      <CaretDownIcon aria-hidden="true" size={16} className="shrink-0 group-open/tool-detail:rotate-180" />
    </summary>
    {children}
  </details>;
}
