"use client";

import { ArrowUpRightIcon, CaretDownIcon, CaretRightIcon, GlobeIcon, PaperclipIcon, TerminalWindowIcon, UsersIcon } from "@phosphor-icons/react/ssr";
import { List, ListItem, cn } from "@agentsfleet/design-system";
import { SUMMARY_ICON, SUMMARY_ROW } from "@/components/domain/shared/summary/summary-row";
import { OverflowLabel, panOverflowLabel } from "@/components/shared/OverflowLabel";
import { WorkSection } from "../../shared/summary/WorkSection";
import { SubagentProse, SubagentText } from "../../activity/tools/SubagentText";
import type { WebSource } from "@/lib/api/turns";
import type { RunResource } from "./recorded-run-resources";

const STATUS_COLOR: Record<RunResource["state"], string> = {
  Running: "text-info", Done: "text-success", Failed: "text-destructive",
  Interrupted: "text-warning", Closed: "text-muted-foreground", "Last seen running": "text-muted-foreground",
};

const RESOURCE_ROW = `${SUMMARY_ROW} min-h-9 rounded-sm py-sm text-label font-medium leading-label hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring max-summary:min-h-11 pointer-coarse:min-h-11`;
const RESOURCE_DISCLOSURE = `${RESOURCE_ROW} cursor-pointer list-none [&::-webkit-details-marker]:hidden`;

export function PreviewOutputs({links}: {links: readonly string[]}) {
  if (!links.length) return null;
  return <>{links.map(href =>
    <a key={href} href={href} target="_blank" rel="noopener noreferrer" onKeyDown={panOverflowLabel} className={RESOURCE_ROW}>
      <GlobeIcon className={SUMMARY_ICON} aria-hidden="true" /><OverflowLabel className="flex-1 font-medium">Launch preview</OverflowLabel><ArrowUpRightIcon className={SUMMARY_ICON} aria-hidden="true" />
    </a>)}</>;
}

/** Only web links without embedded credentials become navigable. */
export function WebSources({pages}: {pages: readonly WebSource[]}) {
  if (!pages.length) return null;
  return <List variant="plain">{pages.map(({url, title}) => {
    const location = URL.parse(url);
    const web = location && (location.protocol === "https:" || location.protocol === "http:");
    const hidden = web && (location.username || location.password || location.search || location.hash);
    const label = hidden ? location.origin : title || url;
    const link = web && !hidden;
    return <ListItem key={url}>{link ?
      <a href={location.href} target="_blank" rel="noopener noreferrer" onKeyDown={panOverflowLabel} className={RESOURCE_ROW}>
        <GlobeIcon className={SUMMARY_ICON} aria-hidden="true" /><OverflowLabel className="flex-1" title={label}>{label}</OverflowLabel>
        <ArrowUpRightIcon className={SUMMARY_ICON} aria-hidden="true" />
      </a> : <details className="group min-w-0">
        <summary onKeyDown={panOverflowLabel} className={RESOURCE_DISCLOSURE}>
          <GlobeIcon className={SUMMARY_ICON} aria-hidden="true" /><OverflowLabel className="flex-1" title={label}>{label}</OverflowLabel>
          <CaretRightIcon className={cn(SUMMARY_ICON, "group-open:rotate-90")} aria-hidden="true" />
        </summary>
        <p className="break-all pl-6 text-label leading-label text-muted-foreground">{label}</p>
      </details>}</ListItem>;
  })}</List>;
}

export function RunResources({rows}: {rows: readonly RunResource[]}) {
  return <>
    <RunResourceSection title="Subagents" Icon={UsersIcon} rows={rows.filter(row => row.kind === "agent")} />
    <RunResourceSection title="Background processes" Icon={TerminalWindowIcon} rows={rows.filter(row => row.kind === "process")} />
  </>;
}

function RunResourceSection({title, Icon, rows}: {title: string; Icon: typeof UsersIcon; rows: readonly RunResource[]}) {
  if (!rows.length) return null;
  return <WorkSection title={title} count={rows.length}>{rows.map(row =>
    <details key={row.key} className="min-w-0">
      <summary onKeyDown={panOverflowLabel} className={RESOURCE_DISCLOSURE}>
        <Icon className={SUMMARY_ICON} aria-hidden="true" /><OverflowLabel className="flex-1" title={row.label}>{row.label}</OverflowLabel>
        <span data-chat-loading={row.state === "Running"} className={cn("shrink-0 whitespace-nowrap text-eyebrow font-normal leading-eyebrow", STATUS_COLOR[row.state])}>{row.state === "Last seen running" ? "Was running" : row.state}</span>
      </summary>
      {row.kind === "agent" ? <div className="space-y-md pt-md pb-lg pl-6 text-label leading-label text-muted-foreground">
        {row.state === "Last seen running" && <p>Last reported running during this run.</p>}
        {row.subagent?.agent.assignment && <SubagentText field="assignment" text={row.subagent.agent.assignment}
          turnId={row.subagent.turnId} callId={row.subagent.agent.assignmentCallId} />}
        {row.subagent?.agent.report && <SubagentText field="report" text={row.subagent.agent.report}
          turnId={row.subagent.turnId} callId={row.subagent.agent.reportCallId} />}
        {(!row.subagent || !row.detail) && <SubagentProse text={row.detail || row.state} />}
      </div> : <pre className="max-h-40 overflow-auto whitespace-pre-wrap break-words pt-md pb-lg pl-6 text-label leading-label text-muted-foreground">{row.state === "Last seen running" ? "Last reported running during this run.\n" : ""}{row.detail || row.state}</pre>}
    </details>
  )}</WorkSection>;
}

export function AttachedSources({files}: {files: readonly {id: string; name: string}[]}) {
  return <details className="group min-w-0"><summary onKeyDown={panOverflowLabel} className={RESOURCE_DISCLOSURE}>
    <PaperclipIcon className={SUMMARY_ICON} aria-hidden="true" /><OverflowLabel className="flex-1 font-medium">{files.length} attached {files.length === 1 ? "file" : "files"}</OverflowLabel><CaretDownIcon className={cn(SUMMARY_ICON, "text-text-dim group-open:rotate-180")} aria-hidden="true" />
  </summary><List className="space-y-0 py-4 pl-16 text-label leading-label text-muted-foreground">
    {files.map(file => <ListItem key={file.id} className="break-all">{file.name}</ListItem>)}
  </List></details>;
}
