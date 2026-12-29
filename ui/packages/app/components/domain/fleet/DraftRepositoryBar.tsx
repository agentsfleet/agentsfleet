import { useState } from "react";
import { RepositoryDirectoryDialog, type RepositoryDirectoryProps } from "./RepositoryDirectoryDialog";
import { CaretDownIcon, FolderSimpleIcon, GitBranchIcon } from "@phosphor-icons/react/ssr";
import { Button } from "@agentsfleet/design-system";
import { splitRepository } from "@/lib/git-branch";

/** Flush narrow repository bar sitting directly atop the New fleet composer frame. */
export function DraftRepositoryBar({repositories, onConfigureBranches, ...directory}: Pick<RepositoryDirectoryProps, "workspace" | "onCommit" | "onConnectionStatus"> & {
  repositories: RepositoryDirectoryProps["selected"];
  onConfigureBranches: () => void;
}) {
  const [open, setOpen] = useState(false);
  const first = repositories[0]?.repository;
  const parts = first && splitRepository(first);
  const label = first ?? "Choose repositories";
  const names = repositories.map((repo) => repo.repository).join(", ");
  const extraCount = repositories.length - 1;

  return (
    <div
      data-composer-part="repositories"
      className="-mb-[var(--radius-lg,22px)] flex min-w-0 items-center gap-lg rounded-t-lg border border-b-0 border-border bg-muted/60 px-md pt-md pb-[calc(var(--radius-lg)+var(--sp-md))] text-muted-foreground [&_button]:transform-none!"
    >
      <RepositoryDirectoryDialog {...directory} open={open} onOpenChange={setOpen} selected={repositories} mode="draft"
        trigger={loading => (
          <Button
            type="button" variant="ghost" size="compact"
            aria-haspopup="dialog"
            title={names || label}
            aria-label={`Choose repositories${names ? `, selected ${names}` : ""}`}
            disabled={loading}
            aria-busy={loading}
            onClick={() => setOpen(true)}
            className="min-h-9 max-w-[58%] min-w-0 gap-1.5 rounded-sm px-md text-label font-medium text-muted-foreground hover:bg-muted hover:text-foreground max-summary:min-h-11 max-summary:max-w-none max-summary:flex-1 max-summary:justify-start max-summary:gap-sm max-summary:px-1.5 pointer-coarse:min-h-11"
          >
            <FolderSimpleIcon size={16} className="shrink-0" aria-hidden="true" />
            <span className="min-w-0 truncate">
              {parts ? <><span className="max-summary:hidden">{parts.owner}/</span>{parts.name}</> : label}
            </span>
            {extraCount > 0 ? (
              <small className="shrink-0 text-eyebrow text-text-dim">+{extraCount}</small>
            ) : null}
            <CaretDownIcon size={16} className="shrink-0" aria-hidden="true" />
          </Button>
        )}
      />
      {repositories.length > 0 ? (
        <Button
          type="button" variant="ghost" size="compact"
          aria-haspopup="dialog"
          aria-label="Configure branches"
          onClick={onConfigureBranches}
          className="min-h-9 shrink-0 gap-1.5 rounded-sm px-md text-label font-medium text-muted-foreground hover:bg-muted hover:text-foreground max-summary:min-h-11 max-summary:gap-sm max-summary:px-1.5 pointer-coarse:min-h-11 max-[22rem]:min-w-11"
        >
          <GitBranchIcon size={16} className="shrink-0" aria-hidden="true" />
          <span className="max-summary:hidden">Configure branches</span>
          <span className="hidden min-[22rem]:max-summary:inline">Branches</span>
        </Button>
      ) : null}
    </div>
  );
}
