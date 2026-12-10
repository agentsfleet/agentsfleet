"use client";

import { useState } from "react";
import { InlineOutputToggle } from "@/components/domain/shared/chat/InlineOutputToggle";
import { useFleetScope, type FleetScope } from "@/components/domain/conversation/stream/FleetScope";
import { TOOL_CALL_READ } from "@/lib/streaming/fleet-tool-call-reader";
import { useToolCallRead } from "./use-tool-call-read";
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

function FullResult({scope, turnId, callId}: {scope: FleetScope; turnId: string; callId: string}) {
  const read = useToolCallRead(scope, turnId, callId);
  if (!read) return <output>Reading full output…</output>;
  if (read.kind !== TOOL_CALL_READ.FULL) return <p>Full output is unavailable.</p>;
  return <><pre className={code}>{resultText(read.call.output)}</pre>{read.call.outputTruncated && <p>The output was cut short.</p>}</>;
}

function Result({outcome, turnId, settled}: {outcome: ToolResult; turnId?: string; settled?: boolean}) {
  const scope = useFleetScope();
  const [expanded, setExpanded] = useState(false);
  const callId = outcome.callId;
  const canRead = scope && turnId && callId && settled;
  const clipped = outcome.outputTail !== undefined || (outcome.outputLineCount ?? 0) > (outcome.outputHead ?? "").split("\n").length;
  return <details><summary className={summary}>Result</summary>
    {outcome.outputHead && <pre className={code}>{resultText(outcome.outputHead)}</pre>}
    {clipped && <p>Showing a preview of the recorded output.</p>}
    {outcome.outputTail && <pre className={code}>{resultText(outcome.outputTail)}</pre>}
    {canRead && <InlineOutputToggle expanded={expanded} onToggle={() => setExpanded(value => !value)} />}
    {canRead && expanded && <FullResult scope={scope} turnId={turnId} callId={callId} />}
  </details>;
}

export function McpActivity({name, args, outcome, turnId, settled}: {name: string; args?: ToolArgs; outcome?: ToolResult; turnId?: string; settled?: boolean}) {
  if (name === "tool_search") return <>{typeof args?.query === "string" && !sensitive.test(args.query) && <p>{args.query}</p>}
    <SearchResults output={outcome?.outputHead ?? ""} /></>;
  return <div className="space-y-sm">
    <p className="font-medium">{name.replace(toolName, "$1 · $2").replaceAll("_", " ")}</p>
    {args && <details><summary className={summary}>Arguments</summary><pre className={code}>{safeJson(args)}</pre></details>}
    {outcome && <Result outcome={outcome} turnId={turnId} settled={settled} />}
  </div>;
}
export function isMcpActivity(name: string) {
  return name === "tool_search" || toolName.test(name);
}
