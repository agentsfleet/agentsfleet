import type { ReactNode } from "react";
import { InlineOutputToggle } from "@/components/domain/shared/chat/InlineOutputToggle";
import { moreLinesLabel, type OutputPreview } from "./copy/tool-call-copy";
import type { ActivityKind } from "./presentation/tool-catalog-activity";
import { TOOL_NAME } from "./presentation/tool-call-shape";
import { ToolPreviewCopy } from "./FleetToolCallBody";

export function resourceList(name: string) {
  return name === TOOL_NAME.LIST_MCP_RESOURCES || name === TOOL_NAME.LIST_MCP_RESOURCE_TEMPLATES;
}

export function compactResult(name: string, kind: ActivityKind) {
  return kind === "agent" || kind === "schedule" || resourceList(name)
    || name === TOOL_NAME.TASK_START || name === TOOL_NAME.TASK_INPUT || name === TOOL_NAME.TASK_CONTROL
    || name === TOOL_NAME.READ_MCP_RESOURCE || name === TOOL_NAME.MESSAGE || name === TOOL_NAME.NOTIFY
    || name === TOOL_NAME.FLEET_ACTIVITY || name === TOOL_NAME.FLEET_STEER;
}

// A runner listing has one server-prefixed JSON object per line. Older
// recordings may already contain the readable URI and name.
function resourceLine(line: string, template: boolean) {
  const split = line.indexOf(": ");
  if (split < 1) return /^[a-z][\w+.-]*:\/\/\S+/i.test(line) ? line : null;
  try {
    const value: unknown = JSON.parse(line.slice(split + 2));
    if (!value || typeof value !== "object") return null;
    const uri = template ? "uriTemplate" in value && value.uriTemplate : "uri" in value && value.uri;
    if (typeof uri !== "string" || !uri) return null;
    const title = "name" in value && typeof value.name === "string" ? value.name : "";
    return line.slice(0, split) + " · " + uri + (title ? " · " + title : "");
  } catch {return null;}
}

export function CompactToolResult({name, inputClipped, preview, fullOutput, toggleOutput}: {
  name: string; inputClipped: boolean; preview: OutputPreview; fullOutput: ReactNode; toggleOutput: (() => void) | undefined;
}) {
  const template = name === TOOL_NAME.LIST_MCP_RESOURCE_TEMPLATES;
  const resources = resourceList(name) ? preview.rows.map(line => resourceLine(line, template)) : [];
  const count = !preview.cut && !preview.hiddenLines && resources.every(Boolean) ? resources.length : 0;
  const rows = preview.rows.map((line, i) => resources[i] ?? line);
  const noun = template ? "template" : "resource";
  const canExpand = inputClipped || !!fullOutput || !!preview.hiddenLines || preview.cut || resources.some((line, i) => line && line !== preview.rows[i]);
  return <div className="flex min-w-0 flex-col gap-sm" data-compact-result="">
    {fullOutput ?? <div className="group/result flex items-start">
      <div className="flex min-w-0 flex-1 flex-col gap-sm whitespace-pre-wrap wrap-anywhere">
        {rows.map((line, i) => <p key={i}>{line}</p>)}
        {preview.note && <p>{preview.note}</p>}
        {count > 0 && <p className="text-eyebrow leading-4 text-text-dim">{count} {noun}{count === 1 ? "" : "s"}</p>}
        {preview.hiddenLines > 0 && <p>{moreLinesLabel(preview.hiddenLines)}</p>}
        {preview.cut && <p>… output continues</p>}
      </div>
      {rows.length > 0 && <div className="flex w-11 shrink-0 justify-end opacity-0 group-hover/result:opacity-100 focus-within:opacity-100 pointer-coarse:opacity-100 [&_button]:after:inset-y-0">
        <ToolPreviewCopy preview={{...preview, rows}} />
      </div>}
    </div>}
    {canExpand && toggleOutput && <InlineOutputToggle expanded={!!fullOutput} onToggle={toggleOutput} />}
  </div>;
}
