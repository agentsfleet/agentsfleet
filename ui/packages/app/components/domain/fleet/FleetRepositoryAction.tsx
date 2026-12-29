import type { FleetLists } from "./FleetListsProvider";
import type { FleetRepository } from "@/lib/api/fleet-detail";
import { useMemo, useState } from "react";
import { CaretRightIcon, GitBranchIcon } from "@phosphor-icons/react/ssr";
import { Button, cn } from "@agentsfleet/design-system";
import { ACCESS_RESOURCE_TYPE, ACCESS_STATUS } from "@/lib/api/fleet-detail";
import { SUMMARY_ICON, SUMMARY_ROW } from "../shared/summary/summary-row";
import { RepositoryDirectoryDialog } from "./RepositoryDirectoryDialog";
import { RepositorySetupLink } from "./RepositoryAccess";

export function FleetRepositoryAction({lists, repositories}: {lists: FleetLists; repositories: readonly FleetRepository[]}) {
  const [open, setOpen] = useState(false);
  const [announcement, setAnnouncement] = useState("");
  const selected = useMemo(() => repositories.filter(repo => repo.provider === "github")
    .map(({repository, base_branch}) => ({provider: "github" as const, repository, base_branch})), [repositories]);
  const access = lists.access;
  const github = access.kind === "ready" && access.items.find(
    entry => entry.resource_type === ACCESS_RESOURCE_TYPE.app && entry.name === "github",
  );

  return <>
    {github && github.status === ACCESS_STATUS.restricted ? (
      <p className="mt-xs text-eyebrow text-muted-foreground">GitHub is restricted for this fleet.</p>
    ) : access.kind === "ready" && !github && selected.length > 0 ? (
      <RepositorySetupLink workspace={lists.workspace} connected={false} />
    ) : null}
    <RepositoryDirectoryDialog open={open} onOpenChange={setOpen} workspace={lists.workspace} selected={selected}
      otherRepositories={repositories.filter(repo => repo.provider !== "github").map(repo => repo.repository)}
      mode="existing"
      onCommit={async next => {
        const refusal = await lists.syncRepositories(next);
        if (!refusal) setAnnouncement("Repository selection updated.");
        return refusal;
      }}
      trigger={loading => (
        <Button variant="ghost" type="button" aria-haspopup="dialog" disabled={loading} aria-busy={loading}
          aria-label={selected.length ? "Manage repositories and branches" : "Add repositories"} onClick={() => setOpen(true)}
          className={cn(SUMMARY_ROW, "h-auto w-full justify-start border-0 p-0 cursor-pointer rounded-sm text-left font-medium text-pulse hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring")}>
          <GitBranchIcon className="size-4 shrink-0" aria-hidden="true" />
          <span className="min-w-0 flex-1 whitespace-nowrap">{selected.length
            ? <><span className="manage-prefix">Manage </span>repos<span className="manage-long">itories</span> and branches</>
            : "Add repositories"}</span>
          <CaretRightIcon className={SUMMARY_ICON} aria-hidden="true" />
        </Button>
      )}
    />
    <output className="sr-only" aria-live="polite">{announcement}</output>
  </>;
}
