import { repositoryHref, type FleetSources } from "@/lib/fleet-sources";
import type { FleetRepository } from "@/lib/api/fleet-detail";
import { SummaryDisclosure } from "@/components/domain/shared/summary/SummaryDisclosure";
import type { WebSource } from "@/lib/api/turns";
import type { FleetTurn } from "@/lib/streaming/fleet-stream-row";
import type { DurableTaskDetails } from "@/components/domain/tasks/use-task-details";
import type { BindFleetQuestion } from "@/components/domain/approvals/FleetQuestion";
import type { ChangeGroup, RecordedChange, RecordedChangeRepository } from "./recorded-changes";
import { type ReactNode, useMemo } from "react";
import Link from "next/link";
import { Button, List, ListItem, Spinner, cn } from "@agentsfleet/design-system";
import { CaretDownIcon, CaretRightIcon, FileTextIcon, FolderSimpleIcon, PaperclipIcon, GitPullRequestIcon } from "@phosphor-icons/react/ssr";
import { panOverflowLabel } from "@/components/shared/OverflowLabel";
import { SUMMARY_ICON, SUMMARY_ROW } from "@/components/domain/shared/summary/summary-row";
import { SummaryRowContent, SummaryTrigger, SummaryValue } from "@/components/domain/shared/summary/SummaryRow";
import { confirmed } from "@/components/domain/tasks/use-task-read";
import { useMessagesShownNote } from "@/components/domain/tasks/FleetTaskProvider";
import { FleetApprovalSummary } from "@/components/domain/approvals/FleetApprovalSummary";
import { useFleetListCommands, useFleetLists } from "@/components/domain/fleet/FleetListsProvider";
import { AttachmentRows, AttachedSources, PreviewOutputs, WebSources } from "./RunResources";
import { WorkSection } from "@/components/domain/shared/summary/WorkSection";
import { SUMMARY_PREVIEW_MAX_ROWS, SummaryItems, SummaryPreview } from "@/components/domain/shared/summary/SummaryPreview";
import { RecordedChangeCounts, RecordedChangeRows } from "./RecordedChangeRows";
import { groupRecordedChanges, recordedChanges, recordedChangeTotals } from "./recorded-changes";

type PullRequestRecord = {target: {url: string; number: number; repository: string}; published: boolean; stale: boolean};

export function WorkOutputs({turns, repositories, details, expectedDetails = details.size, hideEmpty = false, previews = []}: {
  turns?: readonly FleetTurn[]; repositories?: readonly RecordedChangeRepository[]; previews?: readonly string[]; details: DurableTaskDetails; expectedDetails?: number; hideEmpty?: boolean}) {
  const changes = useMemo(() => turns ? recordedChanges(turns, {repositories}) : [], [turns, repositories]);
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
  if (!showOutput && !related.size && !changes.length) return null;
  return <WorkSection title="Results" className="summary-results">
    <ChangesSummary changes={changes} />
    {related.size > 0 && <section aria-label="Pull requests"><SummaryItems kind="pull requests" items={[...related.values()]}>{records => <PullRequestRows records={records} />}</SummaryItems></section>}
    {showOutput && <WorkSection title="Output">
      {hasOutput ? <SummaryPreview kind="outputs" count={previews.length + published.size}>
        {preview => {
          const limit = preview ? SUMMARY_PREVIEW_MAX_ROWS : Infinity;
          return <><PreviewOutputs links={previews.slice(0, limit)} />
            <PullRequestRows records={[...published.values()].slice(0, Math.max(0, limit - previews.length))} /></>;
        }}
      </SummaryPreview> :
        <SummaryValue loading={loading}>{loading ? "Loading outputs…" : unavailable ? "Outputs unavailable." : "No outputs yet."}</SummaryValue>}
    </WorkSection>}
  </WorkSection>;
}

/** Explicit repository metadata is required for repository labels. */
export function ChangesSummary({changes}: {changes: readonly RecordedChange[]}) {
  const note = useMessagesShownNote();
  if (!changes.length) return null;
  const groups = groupRecordedChanges(changes);
  const totals = recordedChangeTotals(changes);
  return <section aria-label="Changes">
    <details open className="group/changes">
      <SummaryTrigger icon={FileTextIcon} trailing={<>
        <span className="flex shrink-0 items-baseline gap-sm text-eyebrow font-normal text-text-dim">
          {changes.length} {changes.length === 1 ? "file" : "files"}
          {totals.kind !== "unknown" && !changes.some(change => change.running) && <RecordedChangeCounts lines={totals} />}
        </span>
        <CaretRightIcon className={`${SUMMARY_ICON} group-open/changes:rotate-90`} aria-hidden="true" />
      </>}>Changes</SummaryTrigger>
      {note && <p className="mb-sm text-eyebrow leading-eyebrow text-text-dim">{note}</p>}
      <SummaryPreview kind="files" count={changes.length}>
        {preview => <ChangeGroups groups={groups} preview={preview} />}
      </SummaryPreview>
    </details>
  </section>;
}

export function WorkSources({sources, files, turns = [], children}: {
  children?: ReactNode; turns?: readonly FleetTurn[]; sources?: FleetSources; files?: readonly {id: string; name: string}[]}) {
  const lists = useFleetLists();
  const note = useMessagesShownNote();
  const configured = lists?.repositories;
  const items = configured?.kind === "ready" ? configured.items : [];
  const attached = new Set(items.filter(repo => repo.provider === "github").map(repo => repo.repository.toLowerCase()));
  const policy = new Set(sources?.repositories.map(name => name.toLowerCase()));
  const repositories = sources?.repositories.filter(repository => !attached.has(repository.toLowerCase())) ?? [];
  const links = useMemo(() => {
    const pages = new Map<string, WebSource>();
    for (const turn of turns) for (const call of turn.tools ?? []) for (const source of call.sources ?? []) {
      if (source.title?.trim() || !pages.has(source.url)) pages.set(source.url, source);
    }
    return [...pages.values()];
  }, [turns]);
  const fileCount = files?.length ?? 0;
  const empty = !items.length && !repositories.length && !links.length && !files?.length;
  return <WorkSection title="Sources" note={files?.length || links.length ? note : undefined} className="summary-sources">
    {configured?.kind === "loading" ? (
      <Spinner size="sm" label="Loading…" data-chat-loading="true" className="text-eyebrow leading-eyebrow" />
    ) : configured?.kind === "failed" ? (
      <SummaryDisclosure label="Repositories unavailable" tone="attention">
        <p>{configured.message}</p>
        <Button variant="outline" size="compact" onClick={lists?.reload}>Try again</Button>
      </SummaryDisclosure>
    ) : empty ? <SummaryValue>No sources configured.</SummaryValue> : null}
    {items.length > 0 && <SummaryItems kind="repositories" items={items}>
      {visible => <List variant="plain" aria-label="Repositories" className="space-y-0 text-label leading-label">
        {visible.map(repo =>
          <SummaryRepositoryRow key={repo.id} repo={repo}
            access={repo.provider === "github" && policy.has(repo.repository.toLowerCase()) ? sources?.access : undefined} />)}
      </List>}
    </SummaryItems>}
    {sources && repositories.length > 0 && <RepositorySources sources={{...sources, repositories}} />}
    {links.length > 0 ? <details className="group/evidence">
      <SummaryTrigger icon={PaperclipIcon} trailing={<>
        <span className="shrink-0 text-eyebrow text-text-dim">{[
          fileCount ? `${fileCount} file${fileCount === 1 ? "" : "s"}` : "",
          `${links.length} link${links.length === 1 ? "" : "s"}`,
        ].filter(Boolean).join(" · ")}</span>
        <CaretDownIcon className={`${SUMMARY_ICON} group-open/evidence:rotate-180`} aria-hidden="true" />
      </>}>Files and links</SummaryTrigger>
      {files?.length ? <AttachmentRows files={files} /> : null}
      <SummaryItems kind="sources" items={links}>{pages => <WebSources pages={pages} />}</SummaryItems>
    </details> : files?.length ? <AttachedSources files={files} /> : null}
    {children}
  </WorkSection>;
}

function SummaryRepositoryRow({repo, access}: {repo: FleetRepository; access?: FleetSources["access"]}) {
  const href = repositoryHref(repo.provider, repo.repository);
  const provider = repo.provider === "github" ? "GitHub" : "GitLab";
  return <ListItem className="py-0">
    <details className="group/checkout min-w-0 flex-1">
      <SummaryTrigger icon={FolderSimpleIcon} title={repo.repository} labelClassName="source-label" trailing={
        <CaretRightIcon className={`${SUMMARY_ICON} group-open/checkout:rotate-90`} aria-hidden="true" />
      }>{repo.repository}</SummaryTrigger>
      <div className="pb-md pl-6 text-eyebrow leading-eyebrow text-text-dim wrap-anywhere">
        <p>Base branch · <span>{repo.base_branch ?? "Repo default"}</span></p>
        {access && <p>{access === "read" ? "Read-only access" : "Write access"}</p>}
        {href && <a href={href} target="_blank" rel="noopener noreferrer" aria-label={`Open ${repo.repository} on ${provider}`}
          className="inline-flex min-h-9 items-center text-label text-pulse hover:underline pointer-coarse:min-h-11">Open on {provider}</a>}
      </div>
    </details>
  </ListItem>;
}

export function WorkApprovals({approvals, scope, inline, bindQuestion}: {inline?: boolean; approvals?: {count: number; href: string}; scope?: {workspaceId: string; fleetId: string; subject: string; revision: number};
  bindQuestion?: BindFleetQuestion}) {
  // An approved or denied access card changes what "Can access" lists.
  const reloadLists = useFleetListCommands()?.reloadAccess;
  if (scope && approvals) return <FleetApprovalSummary key={`${scope.subject}:${scope.workspaceId}:${scope.fleetId}`} workspaceId={scope.workspaceId} fleetId={scope.fleetId} revision={scope.revision} count={approvals.count} inline={inline} onResolved={reloadLists} bindQuestion={bindQuestion} />;
  if (!approvals?.count) return null;
  return <WorkSection title="Needs your approval" count={approvals.count} tone="attention">
    <Button asChild size="sm" className="min-h-11 summary:min-h-10"><Link href={approvals.href} aria-label={`Open fleet with ${approvals.count} pending ${approvals.count === 1 ? "approval" : "approvals"}`}>Open fleet</Link></Button>
  </WorkSection>;
}

function PullRequestRows({records}: {records: readonly PullRequestRecord[]}) {
  return <List variant="plain" className="space-y-sm text-label leading-label">{records.map(({target, published, stale}) => <ListItem key={target.url}>
    <a href={target.url} onKeyDown={panOverflowLabel} target="_blank" rel="noopener noreferrer"
      title={published ? "The fleet published changes to this pull request. Opens on GitHub in a new tab." : "This task targets an existing pull request. Publication is unconfirmed. Opens on GitHub in a new tab."}
      aria-label={`Pull request #${target.number} · ${published ? "Changes published" : target.repository}${stale ? " Last confirmed" : ""}`}
      className={cn(SUMMARY_ROW, "w-full rounded-chip font-medium focus-visible:outline-2 focus-visible:outline-ring")}>
      <SummaryRowContent icon={GitPullRequestIcon} title={target.repository} labelClassName="result-label" trailing={<>
        <span className="shrink-0 text-eyebrow font-normal text-text-dim">{stale ? "Last confirmed" : published ? "Published" : "Related"}</span>
        <CaretRightIcon className={SUMMARY_ICON} aria-hidden="true" />
      </>}>Pull request #{target.number}</SummaryRowContent>
    </a>
  </ListItem>)}</List>;
}

function ChangeGroups({groups, preview}: {groups: ChangeGroup[]; preview: boolean}) {
  let remaining = preview ? SUMMARY_PREVIEW_MAX_ROWS : Infinity;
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
    <SummaryTrigger icon={FolderSimpleIcon} title={label} labelClassName="source-label" trailing={
      <CaretRightIcon className={cn(SUMMARY_ICON, "transition-transform group-open:rotate-90 motion-reduce:transition-none")} aria-hidden="true" />
    }>{single ? label : <>Policy · <span>{label}</span></>}</SummaryTrigger>
    <p className="mt-sm pl-6 text-eyebrow leading-eyebrow text-text-dim">{repositoryAccessDescription(sources)}</p>
    <SummaryItems kind="policy repositories" items={repositories}>{visible => <List variant="plain" className="mt-sm space-y-sm pl-6 text-label leading-label">{visible.map(repository => <ListItem key={repository} className="break-words">
      <a href={`https://github.com/${repository}`} target="_blank" rel="noopener noreferrer" aria-label={single ? `Open ${repository} on GitHub` : undefined} className="hover:underline">{single ? "Open on GitHub" : repository}</a>
    </ListItem>)}</List>}</SummaryItems>
  </details>;
}

function repositoryAccessDescription({access}: FleetSources): string {
  if (access === "read") return "Set up for read-only access.";
  return access === "write" ? "Set up for write access." : "Repository permissions are unspecified.";
}
