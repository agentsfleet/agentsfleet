"use client";

import type { WebSource } from "@/lib/api/turns";
import type { RunResource } from "./recorded-run-resources";
import { CaretDownIcon, CaretRightIcon, GlobeIcon, PaperclipIcon, TerminalWindowIcon, UsersIcon } from "@phosphor-icons/react/ssr";
import { List, ListItem, cn } from "@agentsfleet/design-system";
import { SUMMARY_ICON } from "@/components/domain/shared/summary/summary-row";
import { SummaryLink, SummaryTrigger } from "@/components/domain/shared/summary/SummaryRow";
import { WorkSection } from "@/components/domain/shared/summary/WorkSection";
import { SummaryItems } from "@/components/domain/shared/summary/SummaryPreview";
import { useMessagesShownNote } from "@/components/domain/tasks/FleetTaskProvider";
import { SubagentProse, SubagentText } from "@/components/domain/activity/tools/SubagentText";
import { parseAbsoluteUrl } from "@/components/domain/activity/tools/presentation/tool-call-text";

const STATUS_COLOR: Record<RunResource["state"], string> = {
  Running: "text-info", Done: "text-success", Failed: "text-fleet-failure",
  Interrupted: "text-attention", Closed: "text-muted-foreground", "Last seen running": "text-muted-foreground",
};

export function PreviewOutputs({links}: {links: readonly string[]}) {
  if (!links.length) return null;
  return <>{links.map(href =>
    <SummaryLink key={href} href={href} icon={GlobeIcon}>{links.length === 1 ? "Launch preview" : new URL(href).host}</SummaryLink>)}</>;
}

/** Only web links without embedded credentials become navigable. */
export function WebSources({pages}: {pages: readonly WebSource[]}) {
  return <List variant="plain" className="web-sources">{pages.map(({url, title}) => {
    const location = parseAbsoluteUrl(url);
    const web = location && (location.protocol === "https:" || location.protocol === "http:");
    const hidden = web && (location.username || location.password || location.search || location.hash);
    const label = hidden ? location.origin : title || url;
    const link = web && !hidden;
    return <ListItem key={url}>{link ?
      <SummaryLink href={location.href} icon={GlobeIcon} title={label}>{label}</SummaryLink> : <details className="group min-w-0">
        <SummaryTrigger icon={GlobeIcon} title={label} trailing={
          <CaretRightIcon className={cn(SUMMARY_ICON, "group-open:rotate-90")} aria-hidden="true" />
        }>{label}</SummaryTrigger>
        <p className="break-all pl-6 text-label leading-label text-muted-foreground">{label}</p>
      </details>}</ListItem>;
  })}</List>;
}

export function RunResources({rows}: {rows: readonly RunResource[]}) {
  const agents = rows.filter(row => row.kind === "agent");
  const processes = rows.filter(row => row.kind === "process");
  const note = useMessagesShownNote();
  return <>
    {agents.length > 0 && <WorkSection title="Subagents" count={agents.length} note={note}>
      <SummaryItems kind="subagents" items={agents}>{rows => <RunResourceRows Icon={UsersIcon} rows={rows} />}</SummaryItems>
    </WorkSection>}
    {processes.length > 0 && <WorkSection title="Background processes" count={processes.length} note={note}>
      <SummaryItems kind="background processes" items={processes}>{rows => <RunResourceRows Icon={TerminalWindowIcon} rows={rows} />}</SummaryItems>
    </WorkSection>}
  </>;
}

function RunResourceRows({Icon, rows}: {Icon: typeof UsersIcon; rows: readonly RunResource[]}) {
  return rows.map(row =>
    <details key={row.key} className="min-w-0">
      <SummaryTrigger icon={Icon} title={row.label} trailing={
        <span data-chat-loading={row.state === "Running"} className={cn("shrink-0 whitespace-nowrap text-eyebrow font-normal leading-eyebrow", STATUS_COLOR[row.state])}>{resourceStatus(row)}</span>
      }>{row.label}</SummaryTrigger>
      {row.kind === "agent" ? <div className="space-y-md pt-md pb-lg pl-6 text-label leading-label text-muted-foreground">
        {row.state === "Last seen running" && <p>Last reported running during this run.</p>}
        {row.subagent?.agent.assignment && <SubagentText field="assignment" text={row.subagent.agent.assignment}
          turnId={row.subagent.turnId} callId={row.subagent.agent.assignmentCallId} />}
        {row.subagent?.agent.report && <SubagentText field="report" text={row.subagent.agent.report}
          turnId={row.subagent.turnId} callId={row.subagent.agent.reportCallId} />}
        {(!row.subagent || !row.detail) && <SubagentProse text={row.detail || row.state} />}
      </div> : <div className="space-y-sm pt-md pb-lg pl-6 text-label leading-label text-muted-foreground">
        {row.state === "Last seen running" && <p>No exit status was recorded.</p>}
        {row.detail && <pre className="max-h-40 overflow-auto whitespace-pre-wrap wrap-anywhere">{row.detail}</pre>}
      </div>}
    </details>
  );
}

function resourceStatus({kind, state}: RunResource) {
  if (state === "Last seen running") return kind === "process" ? "Unconfirmed" : "Was running";
  if (state === "Closed" && kind === "process") return "Stopped";
  return state;
}

export function AttachedSources({files}: {files: readonly {id: string; name: string}[]}) {
  return <details className="group min-w-0">
    <SummaryTrigger icon={PaperclipIcon} trailing={<CaretDownIcon className={cn(SUMMARY_ICON, "text-text-dim group-open:rotate-180")} aria-hidden="true" />}>
      {files.length} attached {files.length === 1 ? "file" : "files"}
    </SummaryTrigger>
    <AttachmentRows files={files} />
  </details>;
}

export function AttachmentRows({files}: {files: readonly {id: string; name: string}[]}) {
  return <SummaryItems kind="attachments" items={files}>{visible =>
      <List variant="plain" className="space-y-sm py-sm pl-6 text-label leading-label text-muted-foreground">
        {visible.map(file => <ListItem key={file.id} className="wrap-anywhere">{file.name}</ListItem>)}
      </List>}
    </SummaryItems>;
}
