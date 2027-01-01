"use client";

import { MCP_NAME } from "./presentation/mcp-label";
import { keptRows, linesLeftOut } from "./presentation/kept-output";
import { ToolDisclosure } from "./ToolDisclosure";
import { useState } from "react";
import { List, ListItem } from "@agentsfleet/design-system";
import { InlineOutputToggle } from "@/components/domain/shared/chat/InlineOutputToggle";
import { useFleetScope, type FleetScope } from "@/components/domain/conversation/stream/FleetScope";
import { TOOL_CALL_READ } from "@/lib/streaming/fleet-tool-call-reader";
import { useToolCallRead } from "./use-tool-call-read";
import type { ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import type { ToolResult } from "../replies/fleetReplyMessage";

type ResultProps = {outcome: ToolResult; turnId?: string; settled?: boolean};

const sensitive = /headers?|authorization|cookies?|tokens?|secrets?|password|api[-_]?key|bearer\s/i;
// What stands where text was kept back, so a reader knows something was there.
const HIDDEN_LINE = "[line hidden: it may hold a secret]";
const HIDDEN_VALUE = "[hidden: it may hold a secret]";
const TOOL_LINE = /^mcp__[a-z0-9-]+__[\w.-]+(?: · |: )/;

function safeJson(value: unknown) {
  return JSON.stringify(value, (key, field: unknown) =>
    sensitive.test(key) || (typeof field === "string" && sensitive.test(field)) ? HIDDEN_VALUE : field, 2);
}

const safeLine = (line: string) => sensitive.test(line) ? HIDDEN_LINE : line;

function resultText(output: string) {
  try {return safeJson(JSON.parse(output));}
  catch {return output.split("\n").map(safeLine).join("\n");}
}

/** The tools a search found, and how many more it found than the trace kept. */
function SearchResults({outcome}: {outcome?: ToolResult}) {
  const kept = keptRows(outcome).map(row => row.text);
  const tools = [...new Set(kept.filter(line => TOOL_LINE.test(line)))];
  const missing = linesLeftOut(outcome);
  // A tool described over several lines makes a line count a guess, so it is not given.
  const each = kept.length > 0 && tools.length + 1 >= kept.filter(Boolean).length;
  return <>
    {tools.length > 0 && <List variant="plain" aria-label="Discovered tools" className="flex flex-wrap gap-sm space-y-0">{tools.map(line =>
      <ListItem className="rounded-sm bg-muted px-sm font-mono text-label" key={line}>{safeLine(line)}</ListItem>)}</List>}
    {missing > 0 && <p>{each ? `${missing} more ${missing === 1 ? "tool" : "tools"}` : "More was found than is shown here."}</p>}
  </>;
}

const code = "max-h-64 overflow-auto whitespace-pre-wrap break-words font-mono text-label";

function FullResult({scope, turnId, callId}: {scope: FleetScope; turnId: string; callId: string}) {
  const read = useToolCallRead(scope, turnId, callId);
  if (!read) return <output>Reading full output…</output>;
  if (read.kind !== TOOL_CALL_READ.FULL) return <p>Full output is unavailable.</p>;
  return <><pre className={code}>{resultText(read.call.output)}</pre>{read.call.outputTruncated && <p>The output was cut short.</p>}</>;
}

/** The whole recorded output, read when it is asked for. */
function ReadFullResult({outcome: {callId}, turnId, settled}: ResultProps) {
  const scope = useFleetScope();
  const [expanded, setExpanded] = useState(false);
  if (!scope || !turnId || !callId || !settled) return null;
  return <>
    <InlineOutputToggle expanded={expanded} onToggle={() => setExpanded(value => !value)} />
    {expanded && <FullResult scope={scope} turnId={turnId} callId={callId} />}
  </>;
}

function Result(props: ResultProps) {
  const {outcome} = props;
  const clipped = outcome.outputTail !== undefined || (outcome.outputLineCount ?? 0) > (outcome.outputHead ?? "").split("\n").length;
  return <ToolDisclosure label="Result">
    {outcome.outputHead && <pre className={code}>{resultText(outcome.outputHead)}</pre>}
    {clipped && <p>Showing a preview of the recorded output.</p>}
    {outcome.outputTail && <pre className={code}>{resultText(outcome.outputTail)}</pre>}
    <ReadFullResult {...props} />
  </ToolDisclosure>;
}

export function McpActivity({name, args, outcome, turnId, settled}: {name: string; args?: ToolArgs; outcome?: ToolResult; turnId?: string; settled?: boolean}) {
  if (name === "tool_search") return <>{typeof args?.query === "string" && <p>{sensitive.test(args.query) ? HIDDEN_VALUE : args.query}</p>}
    <SearchResults outcome={outcome} />
    {outcome && (outcome.outputTail !== undefined || linesLeftOut(outcome) > 0) &&
      <ReadFullResult outcome={outcome} turnId={turnId} settled={settled} />}</>;
  return <div className="space-y-sm">
    <p className="font-medium">{name.replace(MCP_NAME, "$1 · $2").replaceAll("_", " ")}</p>
    {args && <ToolDisclosure label="Arguments"><pre className={code}>{safeJson(args)}</pre></ToolDisclosure>}
    {outcome && <Result outcome={outcome} turnId={turnId} settled={settled} />}
  </div>;
}
export function isMcpActivity(name: string) {
  return name === "tool_search" || MCP_NAME.test(name);
}
