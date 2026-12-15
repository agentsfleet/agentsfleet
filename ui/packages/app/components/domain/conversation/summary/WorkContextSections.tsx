import type { FleetSources } from "@/lib/fleet-sources";
import type { WebSource } from "@/lib/api/turns";
import type { FleetTurn } from "@/lib/streaming/fleet-stream-row";
import type { DurableTaskDetails } from "../../tasks/use-task-details";
import { useId, useMemo, useState } from "react";
import Link from "next/link";
import { Button, List, ListItem, Section, cn } from "@agentsfleet/design-system";
import { ArrowUpRightIcon, CaretDownIcon, GitBranchIcon, GitPullRequestIcon } from "@phosphor-icons/react/ssr";
import { SUMMARY_ICON, SUMMARY_ROW } from "@/components/domain/shared/summary/summary-row";
import { OverflowLabel, panOverflowLabel } from "@/components/shared/OverflowLabel";
import { confirmed } from "../../tasks/use-task-read";
import { FleetApprovalSummary } from "../../approvals/FleetApprovalSummary";
import type { BindFleetQuestion } from "../../approvals/FleetQuestion";
import { useFleetLists } from "../../fleet/FleetListsProvider";
import { GRANT_STATUS, githubGrantScope } from "@/lib/api/fleet-detail";
import { AttachedSources, PreviewOutputs, WebSources } from "./RunResources";
import { WorkSection } from "../../shared/summary/WorkSection";
import type { ChangeGroup, RecordedChange, RecordedChangeRepository } from "./recorded-changes";
import { RecordedChangeCounts, RecordedChangeRows } from "./RecordedChangeRows";
import { groupRecordedChanges, recordedChanges } from "./recorded-changes";


export function WorkOutputs({details, expectedDetails = details.size, hideEmpty = false, previews = []}: {previews?: readonly string[]; details: DurableTaskDetails; expectedDetails?: number; hideEmpty?: boolean}) {
  const published = new Map<string, PullRequestRecord>();
  const related = new Map<string, PullRequestRecord>();
  let loading = details.size < expectedDetails;
  let unavailable = false;
  for (const resource of details.values()) {
    const detail = confirmed(resource);
    if (!detail) {
      loading ||= resource.kind === "loading";
      unavailable ||= resource.kind === "failed";
      continue;
    }
    const {target} = detail.context;
    if (target?.kind !== "existing_pr") continue;
    const receipt = detail.publication;
    const delivered = receipt?.state === "confirmed" && receipt.commit !== null && receipt.pull_request_url === target.url;
    const records = delivered ? published : related;
    records.set(target.url, {target, published: delivered, stale: resource.kind !== "ready"});
  }
  for (const url of published.keys()) related.delete(url);

  const hasOutput = previews.length > 0 || published.size > 0;
  const showOutput = hasOutput || loading || unavailable || (!hideEmpty && !related.size);
  return <>
    {showOutput && <WorkSection title="Output">
      {hasOutput ? <><PreviewOutputs links={previews} /><PullRequestRows records={[...published.values()]} /></> :
        <p data-chat-loading={loading} className="text-label leading-label text-muted-foreground">{loading ? "Loading outputs…" : unavailable ? "Outputs unavailable." : "No outputs yet."}</p>}
    </WorkSection>}
    {related.size > 0 && <WorkSection title="Pull requests"><PullRequestRows records={[...related.values()]} /></WorkSection>}
  </>;
}

type PullRequestRecord = {target: {url: string; number: number; repository: string}; published: boolean; stale: boolean};
function PullRequestRows({records}: {records: PullRequestRecord[]}) {
  return <List variant="plain" className="space-y-sm text-label leading-label">{records.map(({target, published, stale}) => <ListItem key={target.url}>
    <a onKeyDown={panOverflowLabel} className={cn(SUMMARY_ROW, "min-h-9 py-sm text-label font-medium leading-label hover:underline pointer-coarse:min-h-11")} href={target.url} target="_blank" rel="noopener noreferrer">
      <GitPullRequestIcon className={SUMMARY_ICON} aria-hidden="true" />
      <OverflowLabel className="flex-1">Pull request #{target.number} · <span className="font-normal text-text-dim">{published ? "Changes published" : target.repository}</span></OverflowLabel>
      {stale ? <span className="shrink-0 whitespace-nowrap text-eyebrow font-normal text-text-dim">Last confirmed</span> : null}
      <ArrowUpRightIcon className={SUMMARY_ICON} aria-hidden="true" /></a>
  </ListItem>)}</List>;
}

export function WorkChanges({turns, repositories}: {turns: readonly FleetTurn[]; repositories?: readonly RecordedChangeRepository[]}) {
  const changes = useMemo(() => recordedChanges(turns, {repositories}), [turns, repositories]);
  return <ChangesSummary changes={changes} />;
}

/** Explicit repository metadata is required for repository labels. */
export function ChangesSummary({changes}: {changes: readonly RecordedChange[]}) {
  const listId = useId();
  const [expanded, setExpanded] = useState(false);
  if (!changes.length) return null;
  const groups = groupRecordedChanges(changes);
  const count = changes.length;
  const canExpand = count > FILE_PREVIEW_LIMIT;
  const showAll = canExpand && expanded;
  return <WorkSection title="Changes">
    <Section id={listId} data-change-paths="" aria-label="Changed file paths" tabIndex={showAll ? 0 : -1} className={cn("block", showAll &&
      "max-h-[min(55dvh,32rem)] overflow-y-auto overscroll-contain rounded-chip focus-visible:outline-2 focus-visible:outline-ring")}>
      <ChangeGroups groups={groups} preview={!showAll} />
    </Section>
    {canExpand && <Button variant="ghost" size="compact" className="min-h-9 gap-1 px-0 text-pulse hover:bg-transparent hover:text-pulse max-summary:min-h-11 pointer-coarse:min-h-11"
      aria-expanded={showAll} aria-controls={listId} onClick={() => setExpanded(value => !value)}>
      <CaretDownIcon aria-hidden="true" className={cn("size-4", showAll && "rotate-180")} />
      {showAll ? "Show fewer files" : `View all ${count} files`}
    </Button>}
  </WorkSection>;
}

const FILE_PREVIEW_LIMIT = 5;

function ChangeGroups({groups, preview}: {groups: ChangeGroup[]; preview: boolean}) {
  let remaining = preview ? FILE_PREVIEW_LIMIT : Infinity;
  return groups.map(group => {
    if (remaining === 0) return null;
    const files = group.changes.slice(0, remaining);
    remaining -= files.length;
    const repository = preview ? groups.length > 1 && group.label : group.repository?.fullName;
    return <div key={group.repository?.id ?? "unbound"}>
      {repository && <p className="my-md flex flex-wrap items-center gap-md text-label leading-label text-muted-foreground [&>span]:ml-auto">
        <strong className="wrap-anywhere font-medium">{repository}</strong>
        {group.changes.length > 1 && <> · {group.changes.length} files{group.changes.some(change => change.running) ? "" : " changed"}
          {group.lines.kind !== "unknown" && <RecordedChangeCounts lines={group.lines} />}</>}
      </p>}
      <RecordedChangeRows changes={files} preview={preview} />
    </div>;
  });
}

export function WorkSources({sources, files, turns = []}: {turns?: readonly FleetTurn[]; sources?: FleetSources; files?: readonly {id: string; name: string}[]}) {
  const grants = useFleetLists()?.grants;
  const accessible = new Set(grants?.kind === "ready" ? grants.items.flatMap(grant => grant.status === GRANT_STATUS.approved
    ? githubGrantScope(grant)?.repositories ?? [] : []).map(repository => repository.toLowerCase()) : []);
  const repositories = sources?.repositories.filter(repository => !accessible.has(repository.toLowerCase())) ?? [];
  const pages = new Map<string, WebSource>();
  for (const source of turns.flatMap(turn => turn.tools?.flatMap(call => call.sources ?? []) ?? [])) {
    if (source.title?.trim() || !pages.has(source.url)) pages.set(source.url, source);
  }
  if (grants && !repositories.length && !files?.length && !pages.size) return null;
  return <WorkSection title="Sources">
    <WebSources pages={[...pages.values()]} />
    {files?.length ? <AttachedSources files={files} /> : null}
    {sources && repositories.length ? <RepositorySources sources={{...sources, repositories}} /> : files?.length || pages.size ? null :
      <p className="text-eyebrow leading-eyebrow text-muted-foreground">No sources configured.</p>}
  </WorkSection>;
}

function RepositorySources({sources}: {sources: FleetSources}) {
  const {repositories} = sources;
  const single = repositories.length === 1;
  const label = single ? repositories[0] : `${repositories.length} repositories`;
  return <details className="group">
    <summary onKeyDown={panOverflowLabel} className={cn(SUMMARY_ROW, "min-h-9 cursor-pointer rounded-chip py-sm text-label leading-label focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring max-summary:min-h-11 pointer-coarse:min-h-11")}>
      <GitBranchIcon className={SUMMARY_ICON} aria-hidden="true" />
      <OverflowLabel className="flex-1 font-medium" title={label}>{label}</OverflowLabel>
      <CaretDownIcon className={cn(SUMMARY_ICON, "transition-transform group-open:rotate-180 motion-reduce:transition-none")} aria-hidden="true" />
    </summary>
    <p className="mt-sm pl-6 text-eyebrow leading-eyebrow text-text-dim">{repositoryAccessDescription(sources)}</p>
    <List variant="plain" className="mt-sm space-y-sm pl-6 text-label leading-label">{repositories.map(repository => <ListItem key={repository} className="break-words">
      <a href={`https://github.com/${repository}`} target="_blank" rel="noopener noreferrer" aria-label={single ? `Open ${repository} on GitHub` : undefined} className="hover:underline">{single ? "Open on GitHub" : repository}</a>
    </ListItem>)}</List>
  </details>;
}

function repositoryAccessDescription({access}: FleetSources): string {
  if (access === "read") return "Set up for read-only access.";
  return access === "write" ? "Set up for write access." : "Repository permissions are unspecified.";
}

export function WorkApprovals({approvals, scope, inline, bindQuestion}: {inline?: boolean; approvals?: {count: number; href: string}; scope?: {workspaceId: string; fleetId: string; subject: string; revision: number};
  bindQuestion?: BindFleetQuestion}) {
  // An approved or denied access card changes what "Can access" lists.
  const reloadLists = useFleetLists()?.reload;
  if (scope && approvals) return <FleetApprovalSummary key={`${scope.subject}:${scope.workspaceId}:${scope.fleetId}`} workspaceId={scope.workspaceId} fleetId={scope.fleetId} revision={scope.revision} count={approvals.count} inline={inline} onResolved={reloadLists} bindQuestion={bindQuestion} />;
  if (!approvals?.count) return null;
  return <WorkSection title="Needs your approval" count={approvals.count} attention>
    <Button asChild size="sm" className="min-h-11 summary:min-h-10"><Link href={approvals.href} aria-label={`Open fleet with ${approvals.count} pending ${approvals.count === 1 ? "approval" : "approvals"}`}>Open fleet</Link></Button>
  </WorkSection>;
}
