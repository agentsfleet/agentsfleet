"use client";

import { CopyButton } from "@agentsfleet/design-system";

export function CodeHeader({language, code}: {language?: string; code: string}) {
  return <div data-code-header="true" className="flex items-center justify-between gap-md border-b border-border bg-muted px-md py-xs text-label">
    <span className="font-sans text-muted-foreground">{language || "Code"}</span>
    <CopyButton value={code} label="Copy code" />
  </div>;
}
