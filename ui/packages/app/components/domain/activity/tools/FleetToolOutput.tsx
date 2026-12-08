"use client";

import { useEffect, useMemo, useState } from "react";
import {
  CopyButton,
  Spinner,
  TerminalPanel,
} from "@agentsfleet/design-system";

import { TOOL_CALL_READ, readToolCall, type ToolCallFull, type ToolCallRead } from "@/lib/streaming/fleet-tool-call-reader";
import { FleetPayloadDisclosure } from "../messages/FleetPayloadDisclosure";
import type { FleetScope } from "../../conversation/stream/FleetScope";
import { ChangedFiles, DiffRows } from "./FleetToolCallBody";
import type { ToolResult } from "../replies/fleetReplyMessage";
import { fullDiff } from "./copy/tool-call-copy";
import { outputLines } from "./presentation/tool-call-text";
import { FleetOutputLine, type NumberedRow } from "./FleetOutputLine";
import { FleetVirtualOutput } from "../messages/FleetVirtualOutput";
import { subagentOutput } from "./SubagentOutput";

// "Show all": one call read in full, its output with line numbers, its edit as
// a whole diff, and its arguments. When the runner kept no full output, the
// head and tail the trace saved stand in.

export const LOADING_LABEL = "Reading the full output…";
export const NOT_KEPT_NOTE = "Full output wasn't kept for this call.";
export const READ_FAILED_NOTE = "Couldn't read the full output; this is what the thread kept.";
export const OUTPUT_CUT_NOTE = "The output was cut short.";
export const ARGS_NOT_KEPT_NOTE = "The arguments were too large to keep.";
const INLINE_OUTPUT_ROWS = 200;
const OUTPUT_TITLE = "Output";
const COPY_OUTPUT_LABEL = "Copy output";
const NOTE_CLASS = "text-body-sm text-text-subtle";

type FleetToolOutputProps = {
  scope: FleetScope;
  turnId: string;
  callId: string;
  name: string;
  outcome: ToolResult | undefined;
  embedded?: boolean;
};

/** Mounted when "show all" is pressed, so the read starts with it and is
 * dropped with it. */
export function FleetToolOutput({ scope, turnId, callId, name, outcome, embedded = false }: FleetToolOutputProps) {
  const read = useToolCallRead(scope, turnId, callId);
  return <section aria-label="Full tool output" className="flex min-w-0 flex-col gap-md">
    <ReadBody read={read} name={name} outcome={outcome} embedded={embedded} />
  </section>;
}

function useToolCallRead({ workspaceId, fleetId }: FleetScope, turnId: string, callId: string): ToolCallRead | null {
  const key = JSON.stringify([workspaceId, fleetId, turnId, callId]);
  const [read, setRead] = useState<{key: string; result: ToolCallRead} | null>(null);
  useEffect(() => {
    const inflight = new AbortController();
    void readToolCall({ workspaceId, fleetId, turnId, callId }, inflight.signal).then((result) => {
      if (!inflight.signal.aborted) setRead({key, result});
    });
    return () => inflight.abort();
  }, [key, workspaceId, fleetId, turnId, callId]);
  return read?.key === key ? read.result : null;
}

function ReadBody({ read, name, outcome, embedded }: { read: ToolCallRead | null; name: string; outcome: ToolResult | undefined; embedded: boolean }) {
  if (read === null) return <Spinner className={`${NOTE_CLASS} gap-xs`} label={LOADING_LABEL} aria-busy={false} />;
  if (read.kind === TOOL_CALL_READ.FULL) return <FullCall call={read.call} name={name} embedded={embedded} />;
  return (
    <>
      <p className={NOTE_CLASS}>{read.kind === TOOL_CALL_READ.NOT_KEPT ? NOT_KEPT_NOTE : READ_FAILED_NOTE}</p>
      <NumberedOutput rows={keptRows(outcome)} copyValue={null} embedded={embedded} />
    </>
  );
}

function FullCall({ call, name, embedded }: { call: ToolCallFull; name: string; embedded: boolean }) {
  const diff = useMemo(() => fullDiff(name, call.args), [name, call.args]);
  const changed = call.changes.length === 0 ? null : <ChangedFiles changes={call.changes} />;
  const rows = useMemo(() => outputLines(call.output).map((text, index) => ({ number: index + 1, text })), [call.output]);
  const report = call.outputTruncated ? null : subagentOutput(name, call.output, call.args);
  return (
    <>
      {diff === null ? changed : <div className="font-mono text-label leading-mono"><DiffRows rows={diff} changes={call.changes} /></div>}
      {report ? <>
        <div className="space-y-xs text-body-sm">{report}</div>
        <FleetPayloadDisclosure json={call.output} label="Recorded output" />
      </> : <NumberedOutput rows={rows} copyValue={call.output} embedded={embedded} />}
      {call.outputTruncated ? <p className={NOTE_CLASS}>{OUTPUT_CUT_NOTE}</p> : null}
      {call.argsTruncated ? <p className={NOTE_CLASS}>{ARGS_NOT_KEPT_NOTE}</p> : null}
      {call.args === undefined ? null : <FleetPayloadDisclosure json={JSON.stringify(call.args)} />}
    </>
  );
}

/** Lines beside their numbers; a row numbered null marks lines left out. */
function NumberedOutput({ rows, copyValue, embedded }: { rows: readonly NumberedRow[]; copyValue: string | null; embedded: boolean }) {
  const copy = copyValue === null ? undefined : <CopyButton value={copyValue} label={COPY_OUTPUT_LABEL} />;
  const body = rows.length > INLINE_OUTPUT_ROWS ? <FleetVirtualOutput rows={rows} /> : <pre className="grid grid-cols-[auto_1fr] gap-x-md p-lg font-mono text-mono leading-mono text-foreground">
        {rows.map((row, index) => (
          <FleetOutputLine key={index} row={row} />
        ))}
      </pre>;
  return embedded ? <div className="min-w-0 border-t border-border">
    {copy && <div className="flex justify-end px-sm">{copy}</div>}
    {body}
  </div> : <TerminalPanel title={OUTPUT_TITLE} tag={copy} bodyClassName="bg-surface-deep">{body}</TerminalPanel>;
}

/** What the trace kept: the head from line 1, then the tail where it falls,
 * the gap marked and any line both ends hold shown once. */
export function keptRows(outcome: ToolResult | undefined): NumberedRow[] {
  const head = outputLines(outcome?.outputHead ?? "");
  const tail = outputLines(outcome?.outputTail ?? "");
  const rows: NumberedRow[] = head.map((text, index) => ({ number: index + 1, text }));
  const count = outcome?.outputLineCount;
  if (count === undefined || tail.length === 0) return rows;
  const firstTail = count - tail.length + 1;
  const firstShown = Math.max(firstTail, head.length + 1);
  if (firstShown > head.length + 1) rows.push({ number: null, text: "" });
  return [...rows, ...tail.slice(firstShown - firstTail).map((text, index) => ({ number: firstShown + index, text }))];
}
