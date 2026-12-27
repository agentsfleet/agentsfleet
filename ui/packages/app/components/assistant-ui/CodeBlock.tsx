"use client";

import type { ReactNode } from "react";
import { CodeHeader } from "./CodeHeader";

export function CodeBlockFrame({language, code, children}: {language?: string; code: string; children: ReactNode}) {
  return <div data-code-block className="overflow-hidden rounded-md border border-border bg-muted">
    <CodeHeader language={language} code={code} />
    {children}
  </div>;
}
