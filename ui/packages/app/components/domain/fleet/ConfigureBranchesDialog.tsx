"use client";

import type { DraftRepository } from "./new-fleet-drafts";
import type { FormEvent } from "react";
import { Fragment, useEffect, useId, useState } from "react";
import {
  Alert,
  Button,
  Dialog,
  DialogContent,
  DialogFooter,
  DialogTitle,
  Input,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Spinner,
} from "@agentsfleet/design-system";
import { FolderSimpleIcon, GitBranchIcon } from "@phosphor-icons/react/ssr";
import { listGithubBranches } from "@/lib/api/fleet-client";
import { requestErrorMessage } from "@/lib/api/live-request";
import { splitRepository, validateBranchName } from "@/lib/git-branch";
import { SWITCHER_LIST_TITLE_CLASS } from "@/components/shared/switcher-styles";

const REPO_DEFAULT_SENTINEL = "\u0000default";
const CUSTOM_BRANCH_SENTINEL = "\u0000custom";
const MAX_BRANCH_CONCURRENCY = 4;
const BRANCH_TIMEOUT_MS = 15_000;

export type ConfigureBranchesProps = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  workspace: string;
  repositories: readonly DraftRepository[];
  onCommit: (next: readonly DraftRepository[]) => Promise<string | null> | string | null | void;
};

type BranchRowDraft = {
  readonly provider: "github";
  readonly repository: string;
  readonly base: string;
  readonly customMode: boolean;
  readonly customInput: string;
  readonly error: string | null;
};

/** Shared branch configuration dialog reused by New fleet and existing fleet Summary. */
export function ConfigureBranchesDialog({
  open,
  onOpenChange,
  workspace,
  repositories,
  onCommit,
}: ConfigureBranchesProps) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent aria-describedby={undefined} className="ph-no-capture ph-no-record">
        <DialogTitle className={SWITCHER_LIST_TITLE_CLASS}>Configure branches</DialogTitle>
        {open ? (
          <ConfigureBranchesBody
            key={workspace}
            workspace={workspace}
            repositories={repositories}
            onCommit={onCommit}
            close={() => onOpenChange(false)}
          />
        ) : null}
      </DialogContent>
    </Dialog>
  );
}

function ConfigureBranchesBody({
  workspace,
  repositories,
  onCommit,
  close,
}: Omit<ConfigureBranchesProps, "open" | "onOpenChange"> & { close: () => void }) {
  const baseId = useId();
  const [rows, setRows] = useState<readonly BranchRowDraft[]>(() =>
    repositories.map((repo) => ({
      provider: repo.provider,
      repository: repo.repository,
      base: repo.base_branch ?? "",
      customMode: false,
      customInput: repo.base_branch ?? "",
      error: null,
    })),
  );
  const [branchesByRepo, setBranchesByRepo] = useState<Readonly<Record<string, readonly string[]>>>(
    {},
  );
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const repoKey = repositories.map((repo) => repo.repository).join("\0");

  useEffect(() => {
    const controller = new AbortController();
    const queue = repoKey ? repoKey.split("\0") : [];

    async function worker() {
      for (let repoName = queue.shift(); repoName !== undefined; repoName = queue.shift()) {
        const split = splitRepository(repoName);
        if (!split) continue;
        try {
          const signal = AbortSignal.any([
            controller.signal,
            AbortSignal.timeout(BRANCH_TIMEOUT_MS),
          ]);
          const page = await listGithubBranches(
            workspace,
            split.owner,
            split.name,
            undefined,
            signal,
          );
          setBranchesByRepo((current) => ({ ...current, [repoName]: page.items }));
        } catch {
          // Leave existing options + custom branch entry usable when branch listing is unavailable.
        }
      }
    }

    const count = Math.min(MAX_BRANCH_CONCURRENCY, queue.length);
    for (let i = 0; i < count; i += 1) {
      void worker();
    }
    return () => controller.abort();
  }, [workspace, repoKey]);

  const updateRow = (index: number, patch: Partial<BranchRowDraft>) => {
    setSaveError(null);
    setRows((current) => current.map((row, idx) => (idx === index ? { ...row, ...patch } : row)));
  };

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (saving) return;
    let firstInvalidIndex = -1;
    const validated = rows.map((row, index) => {
      if (!row.customMode) return { ...row, error: null };
      const err = validateBranchName(row.customInput);
      if (err && firstInvalidIndex === -1) firstInvalidIndex = index;
      return { ...row, error: err };
    });
    if (firstInvalidIndex !== -1) {
      setRows(validated);
      document.getElementById(`${baseId}-custom-${firstInvalidIndex}`)?.focus();
      return;
    }

    const next: DraftRepository[] = validated.map((row) => {
      const value = row.customMode ? row.customInput.trim() : row.base.trim();
      return {
        provider: row.provider,
        repository: row.repository,
        base_branch: value.length > 0 ? value : null,
      };
    });

    setSaving(true);
    setSaveError(null);
    try {
      const refusal = await onCommit(next);
      if (refusal) {
        setSaveError(refusal);
        return;
      }
      close();
    } catch (cause) {
      setSaveError(requestErrorMessage(cause));
    } finally {
      setSaving(false);
    }
  };

  return (
    <form className="flex flex-col" onSubmit={(event) => { void submit(event); }}>
      <div className="divide-y divide-border-subtle">
        {rows.map((row, index) => (
          <BranchRowItem
            key={row.repository}
            baseId={baseId}
            index={index}
            row={row}
            fetched={branchesByRepo[row.repository] ?? []}
            onUpdate={(patch) => updateRow(index, patch)}
          />
        ))}
      </div>

      {saveError ? (
        <Alert variant="destructive" className="mt-md text-label">
          {saveError}
        </Alert>
      ) : null}

      <DialogFooter className="pt-md">
        <Button type="submit" disabled={saving} aria-busy={saving || undefined}>
          {saving ? <Spinner size="sm" aria-hidden="true" /> : null}
          Done
        </Button>
      </DialogFooter>
    </form>
  );
}

function BranchRowItem({
  baseId,
  index,
  row,
  fetched,
  onUpdate,
}: {
  baseId: string;
  index: number;
  row: BranchRowDraft;
  fetched: readonly string[];
  onUpdate: (patch: Partial<BranchRowDraft>) => void;
}) {
  const choices = Array.from(
    new Set([
      ...fetched,
      ...(row.base && !fetched.includes(row.base) ? [row.base] : []),
    ]),
  );
  const selectValue = row.customMode
    ? CUSTOM_BRANCH_SENTINEL
    : row.base || REPO_DEFAULT_SENTINEL;
  const displayLabel = row.customMode
    ? row.customInput.trim() || "Other branch…"
    : row.base || "Repo default";
  const split = splitRepository(row.repository);

  return (
    <div className="grid min-h-11 grid-cols-[minmax(0,1fr)_minmax(0,40%)] items-center gap-sm py-xs text-label max-summary:grid-cols-[minmax(0,1fr)_fit-content(48%)]">
      <span className="flex min-w-0 items-center gap-sm wrap-anywhere">
        <FolderSimpleIcon
          size={15}
          aria-hidden="true"
          className="shrink-0 text-text-dim max-summary:hidden"
        />
        <span className="min-w-0">
          {split ? (
            <Fragment>
              {split.owner}/<wbr />
              {split.name}
            </Fragment>
          ) : (
            row.repository
          )}
        </span>
      </span>
      <div className="flex w-full min-w-0 justify-end overflow-hidden">
        <Select
          value={selectValue}
          onValueChange={(value) => {
            if (value === CUSTOM_BRANCH_SENTINEL) {
              onUpdate({ customMode: true, customInput: row.base, error: null });
              requestAnimationFrame(() => {
                document.getElementById(`${baseId}-custom-${index}`)?.focus();
              });
            } else if (value === REPO_DEFAULT_SENTINEL) {
              onUpdate({ base: "", customMode: false, error: null });
            } else {
              onUpdate({ base: value, customMode: false, error: null });
            }
          }}
        >
          <SelectTrigger
            appearance="composer"
            aria-label={`Base branch for ${row.repository}`}
            title={displayLabel}
            className="h-auto min-h-9 max-w-full min-w-0 overflow-hidden gap-xs px-xs text-label font-normal text-muted-foreground max-summary:min-h-11 pointer-coarse:min-h-11 [&>span:first-child>span]:min-w-0 [&>span:first-child>span]:truncate"
          >
            <span className="flex min-w-0 flex-1 items-center gap-xs overflow-hidden">
              <GitBranchIcon size={15} aria-hidden="true" className="shrink-0" />
              <SelectValue>
                <span className="block truncate">{displayLabel}</span>
              </SelectValue>
            </span>
          </SelectTrigger>
          <SelectContent align="end" collisionPadding={12} className="min-w-40 max-w-[min(20rem,calc(100vw-2rem))]">
            <SelectItem
              value={REPO_DEFAULT_SENTINEL}
              className="min-h-9 wrap-anywhere max-summary:min-h-11 pointer-coarse:min-h-11"
            >
              Repo default
            </SelectItem>
            {choices.map((branch) => (
              <SelectItem
                key={branch}
                value={branch}
                className="min-h-9 wrap-anywhere max-summary:min-h-11 pointer-coarse:min-h-11"
              >
                {branch}
              </SelectItem>
            ))}
            <SelectItem
              value={CUSTOM_BRANCH_SENTINEL}
              className="min-h-9 max-summary:min-h-11 pointer-coarse:min-h-11"
            >
              Other branch…
            </SelectItem>
          </SelectContent>
        </Select>
      </div>
      {row.customMode ? (
        <div className="col-span-full mb-sm space-y-xs">
          <Input
            id={`${baseId}-custom-${index}`}
            type="text"
            aria-label={`Custom branch for ${row.repository}`}
            aria-invalid={row.error ? true : undefined}
            placeholder="Branch name"
            spellCheck={false}
            autoCapitalize="none"
            value={row.customInput}
            onChange={(event) => {
              const nextVal = event.target.value;
              onUpdate({
                customInput: nextVal,
                error: nextVal.trim() ? validateBranchName(nextVal) : null,
              });
            }}
          />
          {row.error ? (
            <p role="alert" className="text-eyebrow text-destructive">
              {row.error}
            </p>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
