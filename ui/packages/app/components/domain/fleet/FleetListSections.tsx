"use client";

import type { ReactNode } from "react";
import type { AccessToggle, ListResource, Removal } from "./FleetListsProvider";
import { useMemo, useRef, useState } from "react";
import dynamic from "next/dynamic";
import Link from "next/link";
import { Button, ConfirmDialog, IconAction, List, ListItem, Spinner, cn } from "@agentsfleet/design-system";
import {
  ArrowUpRightIcon,
  BrainIcon,
  CaretRightIcon,
  ClockIcon,
  FolderSimpleIcon,
  GitBranchIcon,
  KeyIcon,
  LightningIcon,
  PlugsConnectedIcon,
  TrashIcon,
  XIcon,
} from "@phosphor-icons/react/ssr";
import {
  ACCESS_RESOURCE_TYPE,
  ACCESS_STATUS,
  TRIGGER_KIND,
  type FleetAccessEntry,
  type FleetRepository,
  type FleetTrigger,
} from "@/lib/api/fleet-detail";
import { repositoryHref } from "@/lib/fleet-sources";
import { appsSettingsHref } from "@/lib/connectors/completion";
import { splitRepository } from "@/lib/git-branch";
import { requestErrorMessage } from "@/lib/api/live-request";
import { scheduleStateText } from "@/lib/api/schedule-status";
import { SummaryValue } from "../shared/summary/SummaryValue";
import { WorkSection } from "../shared/summary/WorkSection";
import { SummaryDisclosure } from "../shared/summary/SummaryDisclosure";
import { SUMMARY_PREVIEW_ROWS, SummaryPreview, type SummaryPreviewKind } from "../shared/summary/SummaryPreview";
import { OverflowLabel, panOverflowLabel } from "@/components/shared/OverflowLabel";
import { SUMMARY_ICON, SUMMARY_ROW } from "../shared/summary/summary-row";
import { AccessReview } from "../approvals/ApprovalActions";
import { useFleetLists } from "./FleetListsProvider";
import type { DraftRepository } from "./new-fleet-drafts";
import { ConfigureBranchesDialog, RepositoryDirectoryDialog } from "./RepositoryDialogs";

const RecordedWakeups = dynamic(
  () => import("../schedules/RecordedWakeups").then(module => module.RecordedWakeups),
  { ssr: false },
);

type PendingAction = Removal | AccessToggle;
type Row = {
  key: string;
  icon: ReactNode;
  label: string;
  status?: string;
  detail?: ReactNode;
  inlineLabel?: ReactNode;
  action: PendingAction;
  actionLabel: string;
};

type DialogCopy = {title: string; description: string; confirm: string; intent: "default" | "destructive"};

const REMOVAL_ICON = {schedule: TrashIcon, trigger: TrashIcon, memory: XIcon};

/** "Wakes on", "Can access", "Repositories" and "Remembers": what the fleet inherits or configured, each row adjustable by a person. */
export function FleetListSections({workspace}: {workspace?: string}) {
  const lists = useFleetLists();
  const [review, setReview] = useState<string | null>(null);
  const [pending, setPending] = useState<Removal | null>(null);
  const [error, setError] = useState<string | null>(null);
  const accessWrite = useRef(false);
  const [accessPending, setAccessPending] = useState<AccessToggle | null>(null);
  const [accessError, setAccessError] = useState<string | null>(null);
  const [repoDialogOpen, setRepoDialogOpen] = useState(false);
  const [branchDialogOpen, setBranchDialogOpen] = useState(false);
  const [announcement, setAnnouncement] = useState("");
  const repositoriesResource = lists?.repositories;
  const repoItems = useMemo(
    () => (repositoriesResource?.kind === "ready" ? repositoriesResource.items : []),
    [repositoriesResource],
  );
  const githubRepos = useMemo(
    () => repoItems.filter(repo => repo.provider === "github"),
    [repoItems],
  );
  const draftRepos = useMemo<DraftRepository[]>(
    () =>
      githubRepos.map(repo => ({
        provider: "github",
        repository: repo.repository,
        base_branch: repo.base_branch,
      })),
    [githubRepos],
  );
  if (!lists) return null;
  const confirm = async (action: Removal): Promise<void> => {
    const refusal = await lists.remove(action);
    if (refusal) {setError(refusal); return;}
    setPending(null);
  };
  const access = lists.access.kind === "ready" ? lists.access.items : [];
  const changeAccess = async (action: AccessToggle) => {
    accessWrite.current = true;
    setAccessError(null);
    setAccessPending(action);
    try {
      const refusal = await lists.toggleAccess(action).catch(requestErrorMessage);
      if (refusal) setAccessError(`${action.entry.label} · ${refusal}`);
    } finally {
      accessWrite.current = false;
      setAccessPending(null);
    }
  };
  const ask = (action: PendingAction) => {
    if (accessWrite.current && (action.kind === "allow" || action.kind === "restrict")) return;
    if (action.kind === "allow" && action.entry.pending_gate_id) {
      const card = document.querySelector<HTMLElement>("#fleet-approvals [data-approval-gate]");
      if (card && card.dataset.approvalGate === action.entry.pending_gate_id) {
        if (card instanceof HTMLDetailsElement) card.open = true;
        card.focus({preventScroll: true});
        card.scrollIntoView({block: "start"});
      } else setReview(action.entry.pending_gate_id);
      return;
    }
    if (action.kind === "restrict" || action.kind === "allow") {
      void changeAccess(action);
      return;
    }
    setError(null);
    setPending(action);
  };
  const dialog = pending && dialogFor(pending);
  const schedules = workspace && lists.schedules.kind === "ready" && lists.schedules.items.length
    ? <RecordedWakeups workspace={workspace} schedules={lists.schedules.items} /> : null;
  const wakes = merge(lists.schedules, lists.triggers, schedule => ({
    key: schedule.schedule_id, icon: <ClockIcon className={SUMMARY_ICON} aria-hidden="true" />, label: schedule.description,
    status: schedule.status === "active" ? undefined : scheduleStateText(schedule),
    detail: <><p>{schedule.message}</p><p>{schedule.cron} · {schedule.timezone}</p></>,
    action: {kind: "schedule", schedule}, actionLabel: `Delete schedule: ${schedule.description}`,
  }), trigger => triggerRow(trigger, access));
  const wakeRows = schedules && wakes.kind === "ready"
    ? {...wakes, items: wakes.items.filter(row => row.action.kind !== "schedule")} : wakes;
  const hasMcp = access.some(item => item.resource_type === ACCESS_RESOURCE_TYPE.mcp);
  const manageAppsLink = hasMcp
    ? <Link className="flex w-fit min-h-9 items-center gap-1.5 text-eyebrow leading-eyebrow text-pulse hover:underline pointer-coarse:min-h-11"
        href={appsSettingsHref(lists.workspace)}>Manage in Apps &amp; tools<ArrowUpRightIcon size={14} aria-hidden="true" /></Link>
    : null;
  const githubEntry = access.find(
    entry => entry.resource_type === ACCESS_RESOURCE_TYPE.app && entry.name === "github",
  );
  const githubRestricted = githubEntry?.status === ACCESS_STATUS.restricted;
  const githubMissing = lists.access.kind === "ready" && !githubEntry && githubRepos.length > 0;
  const repoActionLabel = repoItems.length > 0 ? "Manage" : "Add";
  const repoHeaderAction = lists.repositories.kind === "ready" ? (
    <Button
      type="button"
      variant="ghost"
      size="compact"
      aria-haspopup="dialog"
      aria-label={`${repoActionLabel} repositories`}
      onClick={() => setRepoDialogOpen(true)}
      className="min-h-7 px-xs text-eyebrow font-semibold text-muted-foreground hover:bg-muted hover:text-foreground pointer-coarse:min-h-11 pointer-coarse:min-w-11"
    >
      {repoActionLabel}
    </Button>
  ) : null;
  return <>
    <ListSection title="Wakes on" footer={schedules} empty={schedules ? "" : "Messages only"} unavailable="Wake-ups unavailable" retry={lists.reload} onAction={ask} resource={wakeRows} />
    <WorkSection title="Repositories" action={repoHeaderAction}>
      {lists.repositories.kind === "loading" ? (
        <Spinner size="sm" label="Loading…" data-chat-loading="true" className="text-eyebrow leading-eyebrow" />
      ) : lists.repositories.kind === "failed" ? (
        <SummaryDisclosure label="Repositories unavailable" tone="attention">
          <p>{lists.repositories.message}</p>
          <Button variant="outline" size="compact" onClick={lists.reload}>Try again</Button>
        </SummaryDisclosure>
      ) : repoItems.length === 0 ? (
        <SummaryValue>No repositories selected</SummaryValue>
      ) : (
        <>
          <List variant="plain" aria-label="Repositories" className="divide-y divide-border-subtle space-y-0 text-label leading-label">
            {repoItems.map(repo => <SummaryRepositoryRow key={repo.id} repo={repo} />)}
          </List>
          {githubRepos.length > 0 && (
            <Button
              type="button"
              variant="ghost"
              size="compact"
              aria-haspopup="dialog"
              onClick={() => setBranchDialogOpen(true)}
              className="mt-xs min-h-7 w-fit gap-1.5 px-0 text-eyebrow font-semibold text-muted-foreground hover:bg-muted hover:text-foreground pointer-coarse:min-h-11"
            >
              <GitBranchIcon size={16} aria-hidden="true" />
              Configure branches
            </Button>
          )}
        </>
      )}
      {githubRestricted ? (
        <p className="mt-xs text-eyebrow text-muted-foreground">GitHub is restricted for this fleet.</p>
      ) : githubMissing ? (
        <p className="mt-xs text-eyebrow text-muted-foreground">
          Connect GitHub in <Link href={appsSettingsHref(lists.workspace, "app-github")} className="text-pulse hover:underline">Apps &amp; tools</Link> to use these repositories.
        </p>
      ) : null}
    </WorkSection>
    <ListSection title="Can access" footer={<>
      {accessError && <p role="alert" className="text-label text-destructive">{accessError}</p>}
      {manageAppsLink}
    </>} empty="No workspace access configured" unavailable="Access list unavailable" retry={lists.reloadAccess} onAction={ask}
      resource={rows(lists.access, entry => [accessRow(entry, access)])} previewKind="access entries" accessPending={accessPending} />
    <ListSection title="Remembers" empty="No pinned memories" unavailable="Memory list unavailable" retry={lists.reload} onAction={ask}
      resource={rows(lists.pinned, memory => [{key: memory.key, icon: <BrainIcon className={SUMMARY_ICON} aria-hidden="true" />, label: memory.content,
        action: {kind: "memory", memory}, actionLabel: `Remove pinned memory: ${memory.key}`}])} />
    <output className="sr-only" aria-live="polite">{announcement}</output>
    <RepositoryDirectoryDialog
      open={repoDialogOpen}
      onOpenChange={setRepoDialogOpen}
      workspace={lists.workspace}
      selected={draftRepos}
      mode="existing"
      onCommit={async next => {
        const refusal = await lists.syncRepositories(next);
        if (!refusal) setAnnouncement("Repository selection updated.");
        return refusal;
      }}
    />
    <ConfigureBranchesDialog
      open={branchDialogOpen}
      onOpenChange={setBranchDialogOpen}
      workspace={lists.workspace}
      repositories={draftRepos}
      onCommit={async next => {
        const refusal = await lists.updateBranches(next);
        if (!refusal) setAnnouncement("Base branches updated.");
        return refusal;
      }}
    />
    {review && <AccessReview key={review} workspace={lists.workspace} fleet={lists.fleet} gateId={review}
      close={() => setReview(null)} reload={lists.reloadAccess} />}
    {pending && dialog && <ConfirmDialog open onOpenChange={() => setPending(null)} title={dialog.title}
      description={dialog.description} confirmLabel={dialog.confirm} intent={dialog.intent} errorMessage={error}
      onConfirm={() => confirm(pending)} />}
  </>;
}

function dialogFor(action: Removal): DialogCopy {
  switch (action.kind) {
    case "schedule":
      return {
        title: "Delete this schedule?",
        description: "The fleet stops waking on this schedule. Earlier activity stays in the chat.",
        confirm: "Delete schedule",
        intent: "destructive",
      };
    case "trigger":
      return {
        title: "Delete this trigger?",
        description: "This trigger will stop waking the fleet. Earlier activity stays in the chat.",
        confirm: "Delete trigger",
        intent: "destructive",
      };
    case "memory":
      return {
        title: "Remove this pinned memory?",
        description: "Future work will continue without this note.",
        confirm: "Remove",
        intent: "destructive",
      };
  }
}

function ListSection({title, empty, unavailable, resource, retry, onAction, footer = null, previewKind, accessPending}: {
  title: string; empty: string; unavailable: string; resource: ListResource<Row>; retry: () => void; onAction: (action: PendingAction) => void; footer?: ReactNode;
  previewKind?: SummaryPreviewKind;
  accessPending?: AccessToggle | null;
}) {
  const renderList = (items: readonly Row[]) => <List variant="plain" aria-label={title} className={cn("text-label leading-label", previewKind === "access entries" && "space-y-0")}>
    {items.map(row => <ResourceRow key={row.key} row={row} onAction={onAction} accessPending={accessPending} />)}
  </List>;
  return <WorkSection title={title}>
    {resource.kind === "loading" ? <Spinner size="sm" label="Loading…" data-chat-loading="true" className="text-eyebrow leading-eyebrow" />
      : resource.kind === "failed" ? <SummaryDisclosure label={unavailable} tone="attention">
        <p>{resource.message}</p>
        <Button variant="outline" size="compact" onClick={retry}>Try again</Button>
      </SummaryDisclosure>
      : resource.items.length === 0 ? empty && <SummaryValue>{empty}</SummaryValue>
      : previewKind ? <SummaryPreview kind={previewKind} count={resource.items.length}>
        {preview => renderList(preview ? resource.items.slice(0, SUMMARY_PREVIEW_ROWS) : resource.items)}
      </SummaryPreview> : renderList(resource.items)}
    {footer}
  </WorkSection>;
}

function ResourceRow({row, onAction, accessPending}: {row: Row; onAction: (action: PendingAction) => void; accessPending?: AccessToggle | null}) {
  const changing = !!accessPending && row.key === accessKey(accessPending.entry);
  return <ListItem className={cn(SUMMARY_ROW, "items-start",
    row.inlineLabel && "max-[361px]:gap-sm summary:max-[801px]:gap-sm")}>
    <span className="flex h-9 shrink-0 items-center max-summary:h-11 pointer-coarse:h-11">{row.icon}</span>
    {row.inlineLabel ? row.inlineLabel
    : <details className="group/resource min-w-0 flex-1">
      <summary onKeyDown={panOverflowLabel} className="flex min-h-9 cursor-pointer list-none items-center gap-xs rounded-chip focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring pointer-coarse:min-h-11 [&::-webkit-details-marker]:hidden">
        <span className="flex min-w-0 flex-1 flex-col">
          <OverflowLabel className={cn("font-medium", row.detail && "group-open/resource:*:w-full! group-open/resource:*:transform-none! group-open/resource:*:whitespace-normal! group-open/resource:*:wrap-anywhere")} title={row.label}>{row.label}</OverflowLabel>
          {row.status ? <span className="text-eyebrow leading-eyebrow text-muted-foreground">{row.status}</span> : null}
        </span>
        <CaretRightIcon aria-hidden="true" className={`${SUMMARY_ICON} group-open/resource:rotate-90`} />
      </summary>
      <div className="space-y-sm pb-md whitespace-pre-wrap wrap-anywhere text-eyebrow leading-eyebrow text-muted-foreground">{row.detail || <p className="text-label leading-label">{row.label}</p>}</div>
    </details>}
    {row.action.kind === "restrict" || row.action.kind === "allow"
      ? <Button variant="ghost" size="compact" aria-label={row.actionLabel} title={row.actionLabel}
          aria-disabled={!!accessPending} aria-busy={changing || undefined}
          className="min-h-9 shrink-0 border-0 px-0 text-label text-muted-foreground max-summary:min-h-11 pointer-coarse:min-h-11"
          onClick={() => onAction(row.action)}>
          {changing && <Spinner size="sm" aria-hidden="true" />}
          {row.action.kind === "restrict" ? "Restrict" : row.action.entry.pending_gate_id ? "Review" : "Allow"}
        </Button>
      : (() => {
          const RemoveIcon = REMOVAL_ICON[row.action.kind];
          return <IconAction variant="ghost" label={row.actionLabel} className="min-h-9 shrink-0 pointer-coarse:min-h-11 pointer-coarse:min-w-11" onClick={() => onAction(row.action)}>
            <RemoveIcon size={16} aria-hidden="true" />
          </IconAction>;
        })()}
  </ListItem>;
}

function appEventLabel(trigger: FleetTrigger, access: readonly FleetAccessEntry[], events?: string): string {
  if (trigger.source === "github") {
    return `GitHub · ${(trigger.repositories ?? []).join(", ") || "every repository"}`;
  }
  const app = access.find(entry => entry.resource_type === ACCESS_RESOURCE_TYPE.app && entry.name === trigger.source);
  return `${app?.label ?? trigger.source} · ${events ?? "every event"}`;
}

function triggerRow(trigger: FleetTrigger, access: readonly FleetAccessEntry[]): Row {
  const icon = <LightningIcon className={SUMMARY_ICON} aria-hidden="true" />;
  const events = trigger.events?.length ? trigger.events.join(", ") : undefined;
  const label = trigger.kind === TRIGGER_KIND.webhook ? `Webhook · ${trigger.source}`
    : trigger.kind === TRIGGER_KIND.appEvent ? appEventLabel(trigger, access, events)
    : trigger.kind === TRIGGER_KIND.mention ? `Slack · ${trigger.channel ?? "any channel"}` : `${trigger.kind} · ${trigger.source}`;
  const detailEvents = trigger.kind === TRIGGER_KIND.appEvent && trigger.source !== "github" ? undefined : events;
  return {key: trigger.id, icon, label, detail: [trigger.url, detailEvents].filter(Boolean).join("\n"), action: {kind: "trigger", trigger}, actionLabel: `Delete trigger: ${label}`};
}

function accessKey(entry: FleetAccessEntry) {
  return `${entry.namespace}:${entry.name}`;
}

function accessRow(entry: FleetAccessEntry, access: readonly FleetAccessEntry[]): Row {
  const isMcp = entry.resource_type === ACCESS_RESOURCE_TYPE.mcp;
  const isRestricted = entry.status === ACCESS_STATUS.restricted;
  const icon = isMcp ? <PlugsConnectedIcon className={SUMMARY_ICON} aria-hidden="true" /> : <KeyIcon className={SUMMARY_ICON} aria-hidden="true" />;
  const status = isRestricted ? (entry.pending_gate_id ? "Restore requested" : "Restricted") : undefined;
  const action: AccessToggle = isRestricted ? {kind: "allow", entry} : {kind: "restrict", entry};
  const actionLabel = `${!isRestricted ? "Restrict" : entry.pending_gate_id ? "Review" : "Allow"} access: ${entry.label}`;
  const badge = isMcp ? "MCP" : undefined;
  const shared = entry.restriction_id && !entry.pending_gate_id
    ? access.filter(row => row.restriction_id === entry.restriction_id && accessKey(row) !== accessKey(entry)) : [];
  const accessStatus = shared.length > 0 ? `Restricted · Allow also affects ${shared.map(row => row.label).join(", ")}` : status;
  if (entry.host) {
    return {
      key: accessKey(entry),
      icon,
      label: entry.label,
      status: accessStatus,
      detail: <p className="font-mono">{entry.resource_type === ACCESS_RESOURCE_TYPE.app ? "Primary destination" : "Sends to"} {entry.host}</p>,
      action,
      actionLabel,
    };
  }
  return {
    key: accessKey(entry),
    icon,
    label: entry.label,
    inlineLabel: <span className="flex min-h-9 min-w-0 flex-1 flex-wrap items-center gap-xs max-summary:min-h-11 pointer-coarse:min-h-11">
      <span className={cn("min-w-0 wrap-anywhere font-medium", isRestricted && "text-muted-foreground")} title={entry.label}>{entry.label}</span>
      {badge ? <small className="shrink-0 rounded-sm border border-border px-sm py-px text-center text-eyebrow font-bold leading-eyebrow tracking-label text-muted-foreground">{badge}</small> : null}
      {accessStatus ? <span className="basis-full text-eyebrow leading-eyebrow text-muted-foreground">{accessStatus}</span> : null}
    </span>,
    action,
    actionLabel,
  };
}

function SummaryRepositoryRow({repo}: {repo: FleetRepository}) {
  const href = repositoryHref(repo.provider, repo.repository);
  const base = repo.base_branch ?? "Repo default";
  const split = splitRepository(repo.repository);
  const title = `${repo.repository} · ${base}`;
  const content = <>
    <FolderSimpleIcon size={16} aria-hidden="true" className="shrink-0 text-muted-foreground" />
    <span className="min-w-0 flex-1 wrap-anywhere">
      <span className="block font-medium group-hover/repo:underline group-focus-visible/repo:underline underline-offset-3">
        {split ? <>{split.owner}/<wbr />{split.name}</> : repo.repository}
      </span>
      <small className="block text-eyebrow leading-eyebrow text-text-dim">{base}</small>
    </span>
    {href ? <ArrowUpRightIcon size={16} aria-hidden="true" className="shrink-0 text-text-dim" /> : null}
  </>;
  return (
    <ListItem className="py-xs">
      {href ? (
        <a
          href={href}
          target="_blank"
          rel="noopener noreferrer"
          title={title}
          aria-label={`${title}, opens in a new tab`}
          className="group/repo flex min-h-9 min-w-0 items-center gap-sm rounded-sm text-label text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring pointer-coarse:min-h-11"
        >
          {content}
        </a>
      ) : (
        <div title={title} className="flex min-h-9 min-w-0 items-center gap-sm text-label text-foreground">
          {content}
        </div>
      )}
    </ListItem>
  );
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
