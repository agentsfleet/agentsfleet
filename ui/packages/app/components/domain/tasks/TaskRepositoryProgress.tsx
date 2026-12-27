import type { DurableTaskDetail } from "@/lib/api/tasks";
import { CaretRightIcon } from "@phosphor-icons/react/ssr";
import { Time } from "@agentsfleet/design-system";

/** Native saved evidence stays distinct from local file edits and new checks. */
export function DurableTaskRepositoryProgress({detail, tracking}: {detail: DurableTaskDetail; tracking?: boolean}) {
  const target = detail.context.target;
  if (!target || target.kind !== "existing_pr") return null;
  const dependency = detail.dependency;
  const publication = detail.publication;
  const published = publication?.state === "confirmed" && publication.pull_request_url === target.url ? publication.commit : null;
  const waiting = dependency?.active && ["ready", "running", "waiting", "blocked"].includes(detail.context.state);
  return <div className="space-y-sm break-words" aria-label="Repository progress">
    {publication && <p className="font-medium">{published ? "Changes published" : "Publication hasn’t been confirmed."}</p>}
    {dependency && <p data-chat-loading={tracking && waiting} className="font-medium">{waiting ? "Waiting for checks" : "Saved check results"}</p>}
    <details className="group/repository text-eyebrow">
      <summary className="flex min-h-10 cursor-pointer items-center gap-xs text-muted-foreground pointer-coarse:min-h-11">
        <CaretRightIcon size={16} aria-hidden="true" className="group-open/repository:rotate-90" />Repository details
      </summary>
      <p>Confirmed repository head · <span className="font-mono break-all">{target.head}</span></p>
      {publication ? <div className="space-y-xs text-eyebrow" aria-label="Publication receipt">
        <p>{published ? "Published head" : `Publication ${publication.state} · no confirmed published head`}
          {published ? <> · <span className="font-mono break-all">{published}</span></> : null}</p>
        <p>Expected parent · <span className="font-mono break-all">{publication.expected_head}</span></p>
        <p>Tested tree · <span className="font-mono break-all">{publication.tested_tree}</span></p>
      </div> : null}
      {dependency ? <>
        <p className="text-eyebrow">Dependency head · <span className="font-mono break-all">{dependency.head}</span></p>
        <p className="text-eyebrow text-muted-foreground">Checks last updated <Time value={dependency.updated_at} />.</p>
        <ul className="space-y-xs" aria-label="Saved check results">
          {dependency.checks.map(check => <li key={check.id}>
            <span>{check.name}</span>
            <span> · {check.status}{check.conclusion ? ` · ${check.conclusion}` : " · no conclusion"}</span>
            {check.app ? <span className="text-eyebrow"> · {check.app}</span> : null}
          </li>)}
        </ul>
      </> : <p className="text-eyebrow text-muted-foreground">No saved check dependency is recorded.</p>}
    </details>
  </div>;
}
