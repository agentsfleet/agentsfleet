import { useId, useState } from "react";
import { CaretDownIcon } from "@phosphor-icons/react/ssr";
import { useFleetScope, type FleetScope } from "../../conversation/stream/FleetScope";
import { FleetMarkdown } from "../../shared/chat/FleetMarkdown";
import { useToolCallRead } from "./use-tool-call-read";
import { readSubagentReceipt, subagentReport } from "./presentation/subagent-receipt";
import { clipMarked } from "./presentation/tool-call-text";

type Props = {text: string; field: "assignment" | "report"; turnId?: string; callId?: string};

export function SubagentText({text, field, turnId, callId}: Props) {
  const scope = useFleetScope();
  const id = useId();
  const [selection, setSelection] = useState("");
  const key = scope && turnId && callId ? JSON.stringify([scope.workspaceId, scope.fleetId, turnId, callId]) : "";
  const preview = field === "assignment" ? clipMarked(text) : text;
  const expanded = !!key && selection === key;
  return <><div className={field === "assignment" ? "my-sm" : undefined} id={id}>{expanded && scope && turnId && callId
    ? <FullSubagentText scope={scope} turnId={turnId} callId={callId} preview={preview} field={field} />
    : <SubagentProse text={preview} />}</div>
    {key && <button type="button" className="flex min-h-11 w-full items-center justify-between gap-md text-start text-activity-caption in-[.fleet-summary]:text-text-dim hover:text-muted-foreground focus-visible:text-muted-foreground summary:min-h-9 pointer-coarse:min-h-11" aria-expanded={expanded} aria-controls={id} onClick={() => setSelection(expanded ? "" : key)}>
    {expanded ? "Show preview" : field === "assignment" ? "Read full assignment" : "Read full report"}
    <CaretDownIcon size={16} aria-hidden="true" className={expanded ? "rotate-180" : undefined} />
  </button>}</>;
}

function FullSubagentText({scope, turnId, callId, preview, field}: {scope: FleetScope; turnId: string; callId: string; preview: string; field: Props["field"]}) {
  const read = useToolCallRead(scope, turnId, callId);
  const call = read?.kind === "full" ? read.call : undefined;
  const receipt = field === "report" && call && !call.outputTruncated ? readSubagentReceipt("wait_agent", call.output) : undefined;
  const full = field === "assignment" && call && !call.argsTruncated ? call.args?.message
    : receipt?.kind === "wait" ? subagentReport(receipt.value) : undefined;
  if (typeof full === "string") return <SubagentProse text={full} />;
  return <><SubagentProse text={preview} /><output className="block text-label text-muted-foreground">
    {read === null ? "Reading the full " + field + "…" : "Full " + field + " unavailable."}
  </output></>;
}

export function SubagentProse({text}: {text: string}) {
  return <div className="min-w-0 wrap-anywhere"><FleetMarkdown external expandable preserveBreaks>{text}</FleetMarkdown></div>;
}
