"use client";

import type { ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import type { ToolResult } from "../replies/fleetReplyMessage";

const toolName = /^mcp__([a-z0-9-]+)__([\w.-]+)$/;
const sensitive = /headers?|authorization|cookies?|tokens?|secrets?|password|api[-_]?key|bearer\s/i;

function safeJson(value: unknown) {
  return JSON.stringify(value, (key, field: unknown) =>
    sensitive.test(key) || (typeof field === "string" && sensitive.test(field)) ? undefined : field, 2);
}

function resultText(output: string) {
  try {return safeJson(JSON.parse(output));}
  catch {return output.split("\n").filter(line => !sensitive.test(line)).join("\n");}
}

function SearchResults({output}: {output: string}) {
  const matches = output.split("\n").filter(line => /^mcp__[a-z0-9-]+__[\w.-]+(?: · |: )/.test(line) && !sensitive.test(line));
  return matches.length > 0 ? <ul aria-label="Discovered tools" className="flex flex-wrap gap-sm">{[...new Set(matches)].map(line =>
    <li className="rounded-sm bg-muted px-sm font-mono text-label" key={line}>{line}</li>)}</ul> : null;
}

const code = "max-h-64 overflow-auto whitespace-pre-wrap break-words font-mono text-label";
const summary = "min-h-9 cursor-pointer content-center p-sm pointer-coarse:min-h-11";

export function McpActivity({name, args, outcome}: {name: string; args?: ToolArgs; outcome?: ToolResult}) {
  if (name === "tool_search") return <>{typeof args?.query === "string" && !sensitive.test(args.query) && <p>{args.query}</p>}
    <SearchResults output={outcome?.outputHead ?? ""} /></>;
  return <div className="space-y-sm">
    <p className="font-medium">{name.replace(toolName, "$1 · $2").replaceAll("_", " ")}</p>
    {args && <details><summary className={summary}>Arguments</summary><pre className={code}>{safeJson(args)}</pre></details>}
    {outcome?.outputHead && <details><summary className={summary}>Result</summary><pre className={code}>{resultText(outcome.outputHead)}</pre></details>}
  </div>;
}
export function isMcpActivity(name: string) {
  return name === "tool_search" || toolName.test(name);
}
