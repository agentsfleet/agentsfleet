"use client";

import { memo, useState } from "react";
import { CaretDownIcon, PlugsConnectedIcon } from "@phosphor-icons/react/ssr";
import type { ToolCallRowProps } from "./FleetToolCallRow";
import { readToolResult } from "../replies/fleetReplyMessage";
import { recordedToolState } from "./presentation/tool-call-activity";

const toolName = /^mcp__([a-z0-9-]+)__([\w.-]+)$/;
const states = {running: "Running", succeeded: "Succeeded", failed: "Failed", interrupted: "Interrupted", settled: "Unconfirmed"} as const;

function SearchResults({output}: {output: string}) {
  const names = [...new Set(output.split("\n").map(line => line.split(": ", 1)[0] ?? "").filter(name => toolName.test(name)))];
  return names.length > 0 ? <ul aria-label="Discovered tools" className="flex flex-wrap gap-sm">{names.map(name =>
    <li className="rounded-sm bg-muted px-sm font-mono text-label" key={name}>{name}</li>)}</ul> : null;
}

// Show public presentation fields from a structured receipt. Transport metadata
// and opaque output do not belong in the conversation.
function ResultPreview({output}: {output?: string}) {
  if (!output) return null;
  try {
    const record: unknown = JSON.parse(output);
    if (record && typeof record === "object" && "title" in record && typeof record.title === "string")
      return <p>{record.title}</p>;
  } catch { /* Text-only receipts use the recorded completion state. */ }
  return null;
}

export const McpActivity = memo(function McpActivity({name, running, args, result}: ToolCallRowProps) {
  const [open, setOpen] = useState(false);
  const receipt = readToolResult(result);
  const state = recordedToolState(name, receipt, running);
  const parts = toolName.exec(name);
  const title = parts ? `${parts[1]} · ${parts[2]?.replaceAll("_", " ")}` : "Search tools";
  return <li data-tool={name} data-state={state} className="min-w-0 text-body-sm">
    <details onToggle={event => setOpen(event.currentTarget.open)}>
      <summary className="flex min-h-9 cursor-pointer list-none items-center gap-sm p-sm pointer-coarse:min-h-11 [&::-webkit-details-marker]:hidden">
        <PlugsConnectedIcon size={16} aria-hidden="true" /><span className="flex-1 wrap-anywhere">{title}</span><small>{states[state]}</small><CaretDownIcon size={16} aria-hidden="true" /></summary>
      {open && <div className="space-y-sm px-md pb-sm">{parts ? <><code>{name}</code>{typeof args.query === "string" && <p>{args.query}</p>}<ResultPreview output={receipt?.outputHead} /></> : <>
        {typeof args.query === "string" && <p>{args.query}</p>}<SearchResults output={receipt?.outputHead ?? ""} /></>}</div>}
    </details>
  </li>;
});
export function isMcpActivity(name: string) {
  return name === "tool_search" || toolName.test(name);
}
