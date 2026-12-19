import type { FleetSources } from "@/lib/fleet-sources";
import type { WebSource } from "@/lib/api/turns";
import type { FleetTurn } from "@/lib/streaming/fleet-stream-row";
import type { DurableTaskDetails } from "@/components/domain/tasks/use-task-details";
import type { BindFleetQuestion } from "@/components/domain/approvals/FleetQuestion";
import type { ChangeGroup, RecordedChange, RecordedChangeRepository } from "./recorded-changes";
import { type ReactNode, useId, useMemo, useState } from "react";
import Link from "next/link";
import { Button, List, ListItem, Section, cn } from "@agentsfleet/design-system";
import { CaretDownIcon, GitBranchIcon, GitPullRequestIcon } from "@phosphor-icons/react/ssr";
import { SUMMARY_ICON } from "@/components/domain/shared/summary/summary-row";
import { SummaryLink, SummaryTrigger, SummaryValue } from "@/components/domain/shared/summary/SummaryRow";
import { confirmed } from "@/components/domain/tasks/use-task-read";
import { FleetApprovalSummary } from "@/components/domain/approvals/FleetApprovalSummary";
import { useFleetLists } from "@/components/domain/fleet/FleetListsProvider";
import { GRANT_STATUS, githubGrantScope } from "@/lib/api/fleet-detail";
import { AttachedSources, PreviewOutputs, WebSources } from "./RunResources";
import { WorkSection } from "@/components/domain/shared/summary/WorkSection";
import { RecordedChangeCounts, RecordedChangeRows } from "./RecordedChangeRows";
import { groupRecordedChanges, recordedChanges } from "./recorded-changes";

type PullRequestRecord = {target: {url: string; number: number; repository: string}; published: boolean; stale: boolean};
const SUMMARY_PREVIEW_ROWS = 5;

export function WorkOutputs({children, details, expectedDetails = details.size, hideEmpty = false, previews = []}: {children?: ReactNode; previews?: readonly string[]; details: DurableTaskDetails; expectedDetails?: number; hideEmpty?: boolean}) {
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
    {related.size > 0 && <WorkSection title="Pull requests"><PullRequestRows records={[...related.values()]} /></WorkSection>}
    {children}
    {showOutput && <WorkSection title="Output">
      {hasOutput ? <><PreviewOutputs links={previews} /><PullRequestRows records={[...published.values()]} /></> :
        <SummaryValue loading={loading}>{loading ? "Loading outputs…" : unavailable ? "Outputs unavailable." : "No outputs yet."}</SummaryValue>}
    </WorkSection>}
  </>;
}

export function WorkChanges({turns, repositories}: {turns: readonly FleetTurn[]; repositories?: readonly RecordedChangeRepository[]}) {
  const changes = useMemo(() => recordedChanges(turns, {repositories}), [turns, repositories]);
  return <ChangesSummary changes={changes} />;
}

/** Explicit repository metadata is required for repository labels. */
export function ChangesSummary({changes}: {changes: readonly RecordedChange[]}) {
  if (!changes.length) return null;
  const groups = groupRecordedChanges(changes);
  return <WorkSection title="Changes">
    <SummaryPreview kind="files" count={changes.length}>
      {preview => <ChangeGroups groups={groups} preview={preview} />}
    </SummaryPreview>
  </WorkSection>;
}

/** Only Summary previews long lists. The transcript keeps the complete record. */
function SummaryPreview({kind, count, children}: {
  kind: "files" | "sources"; count: number; children: (preview: boolean) => ReactNode;
}) {
  const listId = useId();
  const [expanded, setExpanded] = useState(false);
  const files = kind === "files";
  if (!files && count <= SUMMARY_PREVIEW_ROWS) return children(false);
  const canExpand = count > SUMMARY_PREVIEW_ROWS;
  const showAll = canExpand && expanded;
  return <>
    <Section id={listId} data-change-paths={files ? "" : undefined} aria-label={files ? "Changed file paths" : "Web sources"} tabIndex={showAll ? 0 : -1} className={cn("block", showAll &&
      "max-h-[min(55dvh,32rem)] overflow-y-auto overscroll-contain rounded-chip focus-visible:outline-2 focus-visible:outline-ring")}>
      {children(!showAll)}
    </Section>
    {canExpand && <Button variant="ghost" size="compact" className="min-h-9 gap-1 px-0 text-pulse hover:bg-transparent hover:text-pulse max-summary:min-h-11 pointer-coarse:min-h-11"
      aria-expanded={showAll} aria-controls={listId} onClick={() => setExpanded(value => !value)}>
      <CaretDownIcon aria-hidden="true" className={cn("size-4", showAll && "rotate-180")} />
      {showAll ? `Show fewer ${kind}` : `View all ${count} ${kind}`}
    </Button>}
  </>;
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
  const links = [...pages.values()];
  if (grants && !repositories.length && !files?.length && !pages.size) return null;
  return <WorkSection title="Sources">
    <SummaryPreview kind="sources" count={links.length}>
      {preview => <WebSources pages={preview ? links.slice(0, SUMMARY_PREVIEW_ROWS) : links} />}
    </SummaryPreview>
    {files?.length ? <AttachedSources files={files} /> : null}
    {sources && repositories.length ? <RepositorySources sources={{...sources, repositories}} /> : files?.length || pages.size ? null :
      <SummaryValue>No sources configured.</SummaryValue>}
  </WorkSection>;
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

function PullRequestRows({records}: {records: PullRequestRecord[]}) {
  return <List variant="plain" className="space-y-sm text-label leading-label">{records.map(({target, published, stale}) => <ListItem key={target.url}>
    <SummaryLink href={target.url} icon={GitPullRequestIcon} title={target.repository}
      accessibleName={`Pull request #${target.number} · ${published ? "Changes published" : target.repository}${stale ? " Last confirmed" : ""}`}
      trailing={stale ? <span className="shrink-0 whitespace-nowrap text-eyebrow font-normal text-text-dim">Last confirmed</span> : null}>
      {published ? <>Pull request #{target.number} · <span className="font-normal text-text-dim">Changes published</span></>
        : `${target.repository.split("/").at(-1)} PR #${target.number}`}
    </SummaryLink>
  </ListItem>)}</List>;
}

function ChangeGroups({groups, preview}: {groups: ChangeGroup[]; preview: boolean}) {
  let remaining = preview ? SUMMARY_PREVIEW_ROWS : Infinity;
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

function RepositorySources({sources}: {sources: FleetSources}) {
  const {repositories} = sources;
  const single = repositories.length === 1;
  const label = single ? repositories[0] : `${repositories.length} repositories`;
  return <details className="group">
    <SummaryTrigger icon={GitBranchIcon} title={label} trailing={
      <CaretDownIcon className={cn(SUMMARY_ICON, "transition-transform group-open:rotate-180 motion-reduce:transition-none")} aria-hidden="true" />
    }>{label}</SummaryTrigger>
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
