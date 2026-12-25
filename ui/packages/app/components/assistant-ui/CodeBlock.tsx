"use client";

import type { SyntaxHighlighterProps } from "@assistant-ui/react-markdown";
import type { ReactNode } from "react";
import { CodeHeader } from "./CodeHeader";

/** Official Markdown slot; the SDK still owns fences, Pre, Code and streaming. */
export function CodeBlock({node, language, code, components: {Pre, Code}}: SyntaxHighlighterProps) {
  return <CodeBlockFrame language={language} code={code}>
    <Pre node={node}><Code className={language ? `language-${language}` : undefined}>{code}</Code></Pre>
  </CodeBlockFrame>;
}

export function CodeBlockFrame({language, code, children}: {language?: string; code: string; children: ReactNode}) {
  return <div data-code-block className="overflow-hidden rounded-md border border-border bg-muted">
    <CodeHeader language={language} code={code} />
    {children}
  </div>;
}
