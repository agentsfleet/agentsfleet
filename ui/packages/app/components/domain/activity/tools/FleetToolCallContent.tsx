import type { FileChange, ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import type { ToolResult } from "../replies/fleetReplyMessage";
import type { CellState } from "./copy/tool-call-copy";
import { lazy, Suspense, useMemo, useState } from "react";
import { CopyButton, Spinner } from "@agentsfleet/design-system";
import { useFleetScope } from "@/components/domain/conversation/stream/FleetScope";
import { cellDiff, toolCopy } from "./copy/tool-call-copy";
import { DiffRows } from "./FleetToolCallBody";
import { ToolCallDetails } from "./FleetToolCallDetails";
import { FleetCommandResult } from "./FleetCommandResult";
import { TOOL_NAME } from "./presentation/tool-call-shape";
import { clipMarked, pathArg, stringArg } from "./presentation/tool-call-text";

import type { ActivityKind } from "./presentation/tool-catalog-activity";

type Props = {
  kind: ActivityKind;
  name: string; args: ToolArgs | undefined; argsText: string; outcome: ToolResult | undefined;
  state: CellState; settled: boolean; turnId: string;
};

const NO_CHANGES: readonly FileChange[] = [];
const FleetToolOutput = lazy(() => import("./FleetToolOutput").then(module => ({default: module.FleetToolOutput})));
const FULL_OUTPUT_LOADING = <Spinner className="gap-xs px-lg py-sm" label={<span data-chat-loading="true">Loading full output…</span>} aria-busy={false} />;

/** The disclosure owns this subtree. Closed calls never prepare a diff or subscribe to the full-output scope. */
export function ToolCallContent({kind, name, args, argsText, outcome, state, settled, turnId}: Props) {
  const command = name === TOOL_NAME.RUN_COMMAND || name === TOOL_NAME.SHELL;
  const changes = outcome?.changes ?? NO_CHANGES;
  const card = useMemo(() => command ? null : toolCopy(name, args, changes), [command, name, args, changes]);
  const showEdits = name === TOOL_NAME.FILE_EDIT || (name === TOOL_NAME.APPLY_PATCH && changes.length === 0);
  const rows = useMemo(() => showEdits ? cellDiff(name, args) : null, [showEdits, name, args]);
  const [shown, setShown] = useState(false);
  const scope = useFleetScope();
  const callId = outcome?.callId;
  const canShowAll = scope !== null && callId !== undefined && settled;
  if (shown && !canShowAll) setShown(false);
  const toggleOutput = canShowAll ? () => setShown(value => !value) : undefined;
  const fullOutput = shown && canShowAll ? <Suspense fallback={FULL_OUTPUT_LOADING}>
    <FleetToolOutput scope={scope} turnId={turnId} callId={callId} name={name} outcome={outcome} embedded={command} />
  </Suspense> : null;
  if (card === null) {
    const key = name === TOOL_NAME.RUN_COMMAND ? "cmd" : "command";
    const recorded = stringArg(args, key);
    const input = Object.entries(args ?? {}).filter(([field]) => field !== key || recorded === undefined);
    const extra = input.length ? JSON.stringify(Object.fromEntries(input), null, 2) : undefined;
    return <>
      <FleetCommandResult command={recorded === undefined ? "" : clipMarked(recorded)}
        outcome={outcome} state={state} fullOutput={fullOutput} toggleOutput={toggleOutput} />
      {extra === undefined ? null : <details className="text-label">
        <summary className="min-h-11 cursor-pointer content-center rounded-sm p-md sm:min-h-9">Command options</summary>
        <div className="flex items-start gap-sm">
          <pre className="min-w-0 flex-1 overflow-auto whitespace-pre-wrap break-words font-mono">{extra}</pre>
          <CopyButton value={extra} label="Copy input" />
        </div>
      </details>}
    </>;
  }
  return <>
    {rows && rows.length > 0 ? <DiffRows rows={rows} changes={NO_CHANGES} filename={pathArg(args)} confirmed={false} /> : null}
    <ToolCallDetails kind={kind} name={name} args={args} argsText={args === undefined ? undefined : argsText} outcome={outcome}
      state={state} card={card} fullOutput={fullOutput} toggleOutput={toggleOutput} />
  </>;
}
