"use client";

import type { ReactNode } from "react";
import { TerminalWindowIcon } from "@phosphor-icons/react/ssr";
import { CopyButton, OutputPanel, Spinner, cn } from "@agentsfleet/design-system";
import { mono } from "./surfaces";
import { parseAnsi, ansiColor } from "./terminal-ansi";

// Adapted from the official assistant-ui terminal element. See UPSTREAM.md.
const plainText = (line: string) =>
  parseAnsi(line)
    .map((segment) => segment.text)
    .join("");

type TerminalProps = {
  command: string;
  lines: readonly string[];
  done: boolean;
  exitCode?: number | undefined;
  outcome?: "succeeded" | "failed" | "attention" | "recovered" | "interrupted" | "unconfirmed" | undefined;
  sessionId?: string | undefined;
  truncated?: boolean | undefined;
  fullOutput?: ReactNode;
  children?: ReactNode;
};

export function TerminalBlock({command, lines, done, exitCode, outcome, sessionId, truncated, fullOutput, children}: TerminalProps) {
  const state = !done ? "running"
    : outcome === "interrupted" || outcome === "attention" || outcome === "recovered" ? outcome
    : outcome === "failed" || (exitCode !== undefined && exitCode !== 0) ? "failed"
    : outcome === "succeeded" || exitCode === 0 ? "done" : "unconfirmed";

  return (
    <OutputPanel data-slot="terminal-block" data-state={state} footer={done ? <span data-command-outcome="" className={cn(
        state === "failed" && "text-fleet-failure", (state === "interrupted" || state === "attention" || state === "recovered") && "text-(--provider-amber)")}>
        {sessionId !== undefined ? `Process running when recorded · session ${sessionId}` : exitCode !== undefined ? `exit ${exitCode}` : state === "unconfirmed" ? "Outcome unconfirmed" : state === "interrupted" ? "Interrupted" : state === "failed" ? "Failed" : state === "attention" ? "Needs attention" : state === "recovered" ? "Recovered" : "Completed"}
      </span> : null} header={<>
        <TerminalWindowIcon aria-hidden="true" className="size-4 shrink-0" /><span>Command output</span>
        {done ? !fullOutput && lines.length > 0 ? <CopyButton className="ml-auto" value={lines.map(plainText).join("\n")} label="Copy output" /> : null
          : <><Spinner aria-hidden="true" /><span data-chat-loading="true">Running</span></>}
    </>}>
      <div className="flex min-h-0 flex-col gap-sm bg-surface-deep p-lg leading-[1.65] text-muted-foreground">
        {command ? <code className="max-h-64 overflow-auto whitespace-pre-wrap [overflow-wrap:anywhere] text-foreground">{command}</code> : null}
        {fullOutput ? null : <div className="flex flex-col">
          {lines.map((line, index) => (
            <div
              key={`${index}-${line}`}
              className={cn(
                "fade-in animate-in fill-mode-both [overflow-wrap:anywhere] whitespace-pre-wrap duration-300 motion-reduce:animate-none",
              )}
            >
              {parseAnsi(line).map((segment, segmentIndex) => (
                <span
                  key={segmentIndex}
                  className={cn(
                    segment.color !== undefined && ansiColor(segment.color),
                    segment.bold && "font-bold",
                    segment.dim && "opacity-60",
                  )}
                >
                  {segment.text}
                </span>
              ))}
            </div>
          ))}
        </div>}
        {truncated && !fullOutput ? <span className={cn(mono, "text-muted-foreground")}>output truncated</span> : null}
        {!done && <span aria-hidden className="inline-block h-3 w-1.5 bg-blue-500/70" />}
      </div>
      {fullOutput}
      {children && <div className="px-lg pb-md font-sans empty:hidden">{children}</div>}
    </OutputPanel>
  );
}
