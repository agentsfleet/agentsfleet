import { Button, Time } from "@agentsfleet/design-system";
import type { DurableTaskDetail } from "@/lib/api/tasks";

/** Native saved evidence stays distinct from local file edits and new checks. */
export function DurableTaskRepositoryProgress({detail, tracking}: {detail: DurableTaskDetail; tracking?: boolean}) {
  const target = detail.context.target;
  if (!target || target.kind !== "existing_pr") return null;
  const dependency = detail.dependency;
  const publication = detail.publication;
  const published = publication?.state === "confirmed" && publication.pull_request_url === target.url ? publication.commit : null;
  const waiting = dependency?.active && ["ready", "running", "waiting", "blocked"].includes(detail.context.state);
  return <div className="space-y-sm break-words" aria-label="Repository progress">
    <Button asChild variant="link" size="sm" className="h-auto whitespace-normal p-0">
      <a href={target.url} target="_blank" rel="noopener noreferrer">{target.repository} #{target.number}</a>
    </Button>
    <p className="text-eyebrow">Confirmed repository head · <span className="font-mono break-all">{target.head}</span></p>
    <p className="text-eyebrow text-muted-foreground">Local edits and saved recovery files are not a confirmed publication.</p>
    {publication ? <div className="space-y-xs text-eyebrow" aria-label="Publication receipt">
      <p>{published ? "Published head" : `Publication ${publication.state} · no confirmed published head`}
        {published ? <> · <span className="font-mono break-all">{published}</span></> : null}</p>
      <p>Expected parent · <span className="font-mono break-all">{publication.expected_head}</span></p>
      <p>Tested tree · <span className="font-mono break-all">{publication.tested_tree}</span></p>
    </div> : null}
    {dependency ? <>
      <p data-chat-loading={tracking && waiting} className="font-medium">{waiting ? "Waiting for checks" : "Saved check results"}</p>
      <p className="text-eyebrow">Dependency head · <span className="font-mono break-all">{dependency.head}</span></p>
      <p className="text-eyebrow text-muted-foreground">Wait updated <Time value={dependency.updated_at} />. These are saved results, not a fresh remote check.</p>
      <ul className="space-y-xs" aria-label="Saved check results">
        {dependency.checks.map(check => <li key={check.id}>
          <span>{check.name}</span>
          <span> · {check.status}{check.conclusion ? ` · ${check.conclusion}` : " · no conclusion"}</span>
          {check.app ? <span className="text-eyebrow"> · {check.app}</span> : null}
        </li>)}
      </ul>
    </> : <p className="text-eyebrow text-muted-foreground">No saved check dependency is recorded.</p>}
  </div>;
}
