"use client";

import type { ReactNode } from "react";
import type { ListResource, Removal } from "./FleetListsProvider";
import { Fragment, useState } from "react";
import dynamic from "next/dynamic";
import { Button, ConfirmDialog, IconAction, List, ListItem, Spinner, cn } from "@agentsfleet/design-system";
import { BrainIcon, CaretRightIcon, ClockIcon, KeyIcon, LightningIcon, LockKeyIcon, TrashIcon, XIcon } from "@phosphor-icons/react/ssr";
import { GRANT_STATUS, TRIGGER_KIND, githubGrantScope, type FleetGrant, type FleetTrigger, type GithubScope } from "@/lib/api/fleet-detail";
import { isGithubRepository } from "@/lib/fleet-sources";
import { scheduleStateText } from "@/lib/api/schedule-status";
import { SummaryValue } from "../shared/summary/SummaryValue";
import { WorkSection } from "../shared/summary/WorkSection";
import { SummaryDisclosure } from "../shared/summary/SummaryDisclosure";
import { OverflowLabel, panOverflowLabel } from "@/components/shared/OverflowLabel";
import { SUMMARY_ICON, SUMMARY_ROW } from "../shared/summary/summary-row";
import { useFleetLists } from "./FleetListsProvider";

const RecordedWakeups = dynamic(
  () => import("../schedules/RecordedWakeups").then(module => module.RecordedWakeups),
  { ssr: false },
);

type Row = {key: string; icon: ReactNode; label: string; status?: string; detail?: ReactNode; scope?: GithubScope; removal: Removal; removeLabel: string};
const DIALOG: Record<Removal["kind"], {title: string; description: string; confirm: string}> = {
  schedule: {title: "Delete this schedule?", description: "The fleet stops waking on this schedule. Earlier activity stays in the chat.", confirm: "Delete schedule"},
  trigger: {title: "Delete this trigger?", description: "This trigger will stop waking the fleet. Earlier activity stays in the chat.", confirm: "Delete trigger"},
  grant: {title: "Revoke this access?", description: "Work already in progress keeps access. The change applies to future work.", confirm: "Revoke access"},
  memory: {title: "Remove this pinned memory?", description: "Future work will continue without this note.", confirm: "Remove"},
};
const REMOVAL_ICON = {schedule: TrashIcon, trigger: TrashIcon, grant: LockKeyIcon, memory: XIcon};
const APP_EVENT_PROVIDERS = new Map<string, string>([
  ["linear", "Linear"],
  ["jira", "Jira"],
  ["zoho", "Zoho Desk"],
]);

/** "Wakes on", "Can access" and "Remembers": what the fleet set up or was given, each row removable by a person. */
export function FleetListSections({mcpAccess, workspace}: {mcpAccess?: ReactNode; workspace?: string}) {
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
  const schedules = workspace && lists.schedules.kind === "ready" && lists.schedules.items.length
    ? <RecordedWakeups workspace={workspace} schedules={lists.schedules.items} /> : null;
  const wakes = merge(lists.schedules, lists.triggers, schedule => ({
    key: schedule.schedule_id, icon: <ClockIcon className={SUMMARY_ICON} aria-hidden="true" />, label: schedule.description,
    status: schedule.status === "active" ? undefined : scheduleStateText(schedule),
    detail: <><p>{schedule.message}</p><p>{schedule.cron} · {schedule.timezone}</p></>,
    removal: {kind: "schedule", schedule}, removeLabel: `Delete schedule: ${schedule.description}`,
  }), triggerRow);
  const wakeRows = schedules && wakes.kind === "ready"
    ? {...wakes, items: wakes.items.filter(row => row.removal.kind !== "schedule")} : wakes;
  return <>
    <ListSection title="Wakes on" footer={schedules} empty={schedules ? "" : "Messages only"} unavailable="Wake-ups unavailable" retry={lists.reload} onRemove={ask} resource={wakeRows} />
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

function ListSection({title, empty, unavailable, resource, retry, onRemove, footer = null}: {title: string; empty: string; unavailable: string; resource: ListResource<Row>; retry: () => void; onRemove: (removal: Removal) => void; footer?: ReactNode}) {
  return <WorkSection title={title}>
    {resource.kind === "loading" ? <Spinner size="sm" label="Loading…" data-chat-loading="true" className="text-eyebrow leading-eyebrow" />
      : resource.kind === "failed" ? <SummaryDisclosure label={unavailable}>
        <p>{resource.message}</p>
        <Button variant="outline" size="compact" onClick={retry}>Try again</Button>
      </SummaryDisclosure>
      : resource.items.length === 0 ? empty && <SummaryValue>{empty}</SummaryValue>
      : <List variant="plain" aria-label={title} className="text-label leading-label">
        {resource.items.map(row => <ResourceRow key={row.key} row={row} onRemove={onRemove} />)}
      </List>}
    {footer}
  </WorkSection>;
}

function ResourceRow({row, onRemove}: {row: Row; onRemove: (removal: Removal) => void}) {
  const RemoveIcon = REMOVAL_ICON[row.removal.kind];
  return <ListItem className={cn(SUMMARY_ROW, "items-start",
    row.scope && "max-[361px]:gap-sm summary:max-[801px]:gap-sm")}>
    <span className="flex h-9 shrink-0 items-center max-summary:h-11 pointer-coarse:h-11">{row.icon}</span>
    {row.scope ? <GithubGrantLabel scope={row.scope} />
    : <details className="group/resource min-w-0 flex-1">
      <summary onKeyDown={panOverflowLabel} className="flex min-h-9 cursor-pointer list-none items-center gap-xs rounded-chip focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring pointer-coarse:min-h-11 [&::-webkit-details-marker]:hidden">
        <OverflowLabel className={cn("flex-1 font-medium", row.detail && "group-open/resource:*:w-full! group-open/resource:*:transform-none! group-open/resource:*:whitespace-normal! group-open/resource:*:wrap-anywhere")} title={row.label}>{row.label}</OverflowLabel>
        {row.status ? <span className="max-w-1/2 truncate text-eyebrow text-muted-foreground group-open/resource:whitespace-normal">{row.status}</span> : null}
        <CaretRightIcon aria-hidden="true" className={`${SUMMARY_ICON} group-open/resource:rotate-90`} />
      </summary>
      <div className="space-y-sm pb-md whitespace-pre-wrap wrap-anywhere text-eyebrow leading-eyebrow text-muted-foreground">{row.detail || <p className="text-label leading-label">{row.label}</p>}</div>
    </details>}
    {row.scope ? <Button variant="ghost" size="compact" aria-label={row.removeLabel} title={row.removeLabel}
      className="min-h-9 shrink-0 border-0 px-0 text-label text-muted-foreground max-summary:min-h-11 pointer-coarse:min-h-11" onClick={() => onRemove(row.removal)}>Revoke</Button>
    : <IconAction variant="ghost" label={row.removeLabel} className="min-h-9 shrink-0 pointer-coarse:min-h-11 pointer-coarse:min-w-11" onClick={() => onRemove(row.removal)}>
      <RemoveIcon size={16} aria-hidden="true" />
    </IconAction>}
  </ListItem>;
}

function GithubGrantLabel({scope}: {scope: GithubScope}) {
  const repositories = [...new Set(scope.repositories)];
  const access = scope.access === "write" ? "Read and write" : "Read only";
  return <span className="min-w-0 flex-1 self-center wrap-anywhere text-eyebrow leading-label font-medium" title={`${repositories.join(", ")} · ${access}`}>
    {repositories.map((repository, index) => <Fragment key={repository}>
      {index > 0 ? ", " : null}
      {isGithubRepository(repository)
        ? <a href={`https://github.com/${repository}`} target="_blank" rel="noopener noreferrer" className="underline underline-offset-4">{repository}</a>
        : repository}
    </Fragment>)}<span className="sr-only">{` · ${access}`}</span>
  </span>;
}

function appEventLabel(trigger: FleetTrigger, events?: string): string {
  if (trigger.source === "github") {
    return `GitHub · ${(trigger.repositories ?? []).join(", ") || "every repository"}`;
  }
  return `${APP_EVENT_PROVIDERS.get(trigger.source) ?? trigger.source} · ${events ?? "every event"}`;
}

function triggerRow(trigger: FleetTrigger): Row {
  const icon = <LightningIcon className={SUMMARY_ICON} aria-hidden="true" />;
  const events = trigger.events?.length ? trigger.events.join(", ") : undefined;
  const label = trigger.kind === TRIGGER_KIND.webhook ? `Webhook · ${trigger.source}`
    : trigger.kind === TRIGGER_KIND.appEvent ? appEventLabel(trigger, events)
    : trigger.kind === TRIGGER_KIND.mention ? `Slack · ${trigger.channel ?? "any channel"}` : `${trigger.kind} · ${trigger.source}`;
  const detailEvents = trigger.kind === TRIGGER_KIND.appEvent && trigger.source !== "github" ? undefined : events;
  return {key: trigger.id, icon, label, detail: [trigger.url, detailEvents].filter(Boolean).join("\n"), removal: {kind: "trigger", trigger}, removeLabel: `Delete trigger: ${label}`};
}

function grantRow(grant: FleetGrant): Row {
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
