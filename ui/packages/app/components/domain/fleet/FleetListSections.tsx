"use client";

import type { ReactNode } from "react";
import type { FleetOutput, ListResource, Removal } from "./FleetListsProvider";
import { Fragment, useState } from "react";
import { Button, ConfirmDialog, IconAction, List, ListItem, Spinner, cn } from "@agentsfleet/design-system";
import { BrainIcon, CaretRightIcon, ClockIcon, GlobeIcon, KeyIcon, LightningIcon, LockKeyIcon, PaperPlaneRightIcon, TrashIcon, XIcon } from "@phosphor-icons/react/ssr";
import { GRANT_STATUS, TRIGGER_KIND, githubGrantScope, type FleetGrant, type FleetTrigger, type GithubScope } from "@/lib/api/fleet-detail";
import { isGithubRepository } from "@/lib/fleet-sources";
import { scheduleStateText } from "@/lib/api/schedule-status";
import { WorkSection } from "../shared/summary/WorkSection";
import { SummaryDisclosure } from "../shared/summary/SummaryDisclosure";
import { OverflowLabel, panOverflowLabel } from "@/components/shared/OverflowLabel";
import { SUMMARY_ICON, SUMMARY_ROW } from "../shared/summary/summary-row";
import { useFleetLists } from "./FleetListsProvider";

type Row = {key: string; icon: ReactNode; label: string; status?: string; detail?: ReactNode; scope?: GithubScope; removal: Removal; removeLabel: string};
const DIALOG: Record<Removal["kind"], {title: string; description: string; confirm: string}> = {
  schedule: {title: "Delete this schedule?", description: "The fleet stops waking on this schedule. Earlier activity stays in the chat.", confirm: "Delete schedule"},
  trigger: {title: "Delete this trigger?", description: "This trigger will stop waking the fleet. Earlier activity stays in the chat.", confirm: "Delete trigger"},
  grant: {title: "Revoke this access?", description: "Work already in progress keeps access. The change applies to future work.", confirm: "Revoke access"},
  memory: {title: "Remove this pinned memory?", description: "Future work will continue without this note.", confirm: "Remove"},
};
const REMOVAL_ICON = {schedule: TrashIcon, trigger: TrashIcon, grant: LockKeyIcon, memory: XIcon};

/** "Wakes on", "Can access" and "Remembers": what the fleet set up or was given, each row removable by a person. */
export function FleetListSections({mcpAccess}: {mcpAccess?: ReactNode}) {
  const lists = useFleetLists();
  const [removing, setRemoving] = useState<Removal | null>(null);
  const [error, setError] = useState<string | null>(null);
  if (!lists) return null;
  const confirm = async (removal: Removal): Promise<void> => {
    const refusal = await lists.remove(removal);
    if (refusal) {setError(refusal); return;}
    setRemoving(null);
  };
  const ask = (removal: Removal) => {setError(null); setRemoving(removal);};
  const dialog = removing ? DIALOG[removing.kind] : DIALOG.memory;
  const wakes = merge(lists.schedules, lists.triggers, schedule => ({
    key: schedule.schedule_id, icon: <ClockIcon className={SUMMARY_ICON} aria-hidden="true" />, label: schedule.description,
    status: schedule.status === "active" ? undefined : scheduleStateText(schedule),
    detail: <><p>{schedule.message}</p><p>{schedule.cron} · {schedule.timezone}</p></>,
    removal: {kind: "schedule", schedule}, removeLabel: `Delete schedule: ${schedule.description}`,
  }), triggerRow);
  return <>
    <ListSection title="Wakes on" empty="Messages only" unavailable="Wake-ups unavailable" retry={lists.reload} onRemove={ask} resource={wakes} />
    <ReportsToSection output={lists.output} />
    <ListSection title="Can access" footer={mcpAccess} empty={mcpAccess ? "" : "No approved access"} unavailable="Access list unavailable" retry={lists.reload} onRemove={ask}
      resource={rows(lists.grants, grant => grant.status === GRANT_STATUS.approved ? [grantRow(grant)] : [])} />
    <ListSection title="Remembers" empty="No pinned memories" unavailable="Memory list unavailable" retry={lists.reload} onRemove={ask}
      resource={rows(lists.pinned, memory => [{key: memory.key, icon: <BrainIcon className={SUMMARY_ICON} aria-hidden="true" />, label: memory.content,
        removal: {kind: "memory", memory}, removeLabel: `Remove pinned memory: ${memory.key}`}])} />
    <ConfirmDialog open={removing !== null} onOpenChange={() => setRemoving(null)} title={dialog.title}
      description={dialog.description} confirmLabel={dialog.confirm} intent="destructive" errorMessage={error}
      onConfirm={removing ? () => confirm(removing) : undefined} />
  </>;
}

function ReportsToSection({output}: {output: FleetOutput | null}) {
  const providerLabel = output ? PROVIDER_LABEL[output.provider] ?? output.provider : null;
  return <WorkSection title="Reports to">
    {output ? <div className={cn(SUMMARY_ROW, "min-h-9 items-center text-label leading-label")}>
      <PaperPlaneRightIcon className={SUMMARY_ICON} aria-hidden="true" />
      <span className="min-w-0 flex-1 truncate font-medium" title={`${providerLabel} · ${output.address}`}>
        {providerLabel} · {output.address}
      </span>
      {output.mode === "quiet_ok" ? <span className="shrink-0 text-eyebrow text-muted-foreground">Quiet if clear</span> : null}
    </div> : <p className="text-label leading-label text-muted-foreground">In chat only</p>}
  </WorkSection>;
}

const PROVIDER_LABEL: Record<string, string> = {
  slack: "Slack",
  github: "GitHub",
  linear: "Linear",
  jira: "Jira",
  zoho: "Zoho",
};

function ListSection({title, empty, unavailable, resource, retry, onRemove, footer = null}: {title: string; empty: string; unavailable: string; resource: ListResource<Row>; retry: () => void; onRemove: (removal: Removal) => void; footer?: ReactNode}) {
  return <WorkSection title={title}>
    {resource.kind === "loading" ? <Spinner size="sm" label="Loading…" data-chat-loading="true" className="text-eyebrow leading-eyebrow" />
      : resource.kind === "failed" ? <SummaryDisclosure label={unavailable}>
        <p>{resource.message}</p>
        <Button variant="outline" size="compact" onClick={retry}>Try again</Button>
      </SummaryDisclosure>
      : resource.items.length === 0 ? <p className="text-label leading-label text-muted-foreground">{empty}</p>
      : <List variant="plain" aria-label={title} className="space-y-sm text-label leading-label">
        {resource.items.map(row => <ResourceRow key={row.key} row={row} onRemove={onRemove} />)}
      </List>}
    {footer}
  </WorkSection>;
}

function ResourceRow({row, onRemove}: {row: Row; onRemove: (removal: Removal) => void}) {
  const RemoveIcon = REMOVAL_ICON[row.removal.kind];
  return <ListItem className={cn(SUMMARY_ROW, "min-h-9 items-start pointer-coarse:min-h-11")}>
    <span className="flex h-9 shrink-0 items-center pointer-coarse:h-11">{row.icon}</span>
    {row.scope ? <GithubGrantLabel scope={row.scope} />
    : <details className="group/resource min-w-0 flex-1">
      <summary onKeyDown={panOverflowLabel} className="flex min-h-9 cursor-pointer list-none items-center gap-xs rounded-chip focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring pointer-coarse:min-h-11 [&::-webkit-details-marker]:hidden">
        <OverflowLabel className={cn("flex-1 font-medium", row.detail && "group-open/resource:*:w-full! group-open/resource:*:transform-none! group-open/resource:*:whitespace-normal! group-open/resource:*:wrap-anywhere")} title={row.label}>{row.label}</OverflowLabel>
        {row.status ? <span className="max-w-1/2 truncate text-eyebrow text-muted-foreground group-open/resource:whitespace-normal">{row.status}</span> : null}
        <CaretRightIcon aria-hidden="true" className={`${SUMMARY_ICON} group-open/resource:rotate-90`} />
      </summary>
      <div className="space-y-sm pb-md whitespace-pre-wrap wrap-anywhere text-eyebrow leading-eyebrow text-muted-foreground">{row.detail || <p className="text-label leading-label">{row.label}</p>}</div>
    </details>}
    <IconAction variant="ghost" label={row.removeLabel} className="min-h-9 shrink-0 pointer-coarse:min-h-11 pointer-coarse:min-w-11" onClick={() => onRemove(row.removal)}>
      <RemoveIcon size={16} aria-hidden="true" />
    </IconAction>
  </ListItem>;
}

function GithubGrantLabel({scope}: {scope: GithubScope}) {
  const repositories = [...new Set(scope.repositories)];
  const access = scope.access === "write" ? "Read and write" : "Read only";
  return <span className="min-w-0 flex-1 self-center wrap-anywhere font-medium" title={`${repositories.join(", ")} · ${access}`}>
    {repositories.map((repository, index) => <Fragment key={repository}>
      {index > 0 ? ", " : null}
      {isGithubRepository(repository)
        ? <a href={`https://github.com/${repository}`} target="_blank" rel="noopener noreferrer" className="hover:underline">{repository}</a>
        : repository}
    </Fragment>)}{` · ${access}`}
  </span>;
}

function triggerRow(trigger: FleetTrigger): Row {
  const icon = <LightningIcon className={SUMMARY_ICON} aria-hidden="true" />;
  const label = trigger.kind === TRIGGER_KIND.webhook ? `Webhook · ${trigger.source}`
    : trigger.kind === TRIGGER_KIND.appEvent ? `GitHub · ${(trigger.repositories ?? []).join(", ") || "every repository"}`
    : trigger.kind === TRIGGER_KIND.mention ? `Slack · ${trigger.channel ?? "any channel"}` : `${trigger.kind} · ${trigger.source}`;
  const events = trigger.events?.length ? trigger.events.join(", ") : undefined;
  return {key: trigger.id, icon, label, detail: [trigger.url, events].filter(Boolean).join("\n"), removal: {kind: "trigger", trigger}, removeLabel: `Delete trigger: ${label}`};
}

function grantRow(grant: FleetGrant): Row {
  if (grant.kind === "host") {
    return {key: grant.id, icon: <GlobeIcon className={SUMMARY_ICON} aria-hidden="true" />, label: grant.name,
      detail: "Web host for future runs", removal: {kind: "grant", grant}, removeLabel: `Revoke web access: ${grant.name}`};
  }
  return {key: grant.id, icon: <KeyIcon className={SUMMARY_ICON} aria-hidden="true" />, label: grant.name,
    scope: githubGrantScope(grant) ?? undefined,
    removal: {kind: "grant", grant}, removeLabel: `Revoke access: ${grant.name}`};
}

function rows<T>(resource: ListResource<T>, toRows: (item: T) => Row[]): ListResource<Row> {
  return resource.kind === "ready" ? {kind: "ready", items: resource.items.flatMap(toRows)} : resource;
}

// Schedules and triggers are one list to a person: either fails, and the list is not whole.
function merge<A, B>(left: ListResource<A>, right: ListResource<B>, leftRow: (item: A) => Row, rightRow: (item: B) => Row): ListResource<Row> {
  if (left.kind === "failed") return left;
  if (right.kind === "failed") return right;
  if (left.kind === "loading" || right.kind === "loading") return {kind: "loading"};
  return {kind: "ready", items: [...left.items.map(leftRow), ...right.items.map(rightRow)]};
}
