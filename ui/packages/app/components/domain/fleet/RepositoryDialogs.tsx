"use client";

import type { DraftRepository } from "./new-fleet-drafts";
import type { FormEvent, KeyboardEvent } from "react";
import { Fragment, useEffect, useId, useMemo, useRef, useState } from "react";
import Link from "next/link";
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
  cn,
} from "@agentsfleet/design-system";
import { FolderSimpleIcon, GitBranchIcon } from "@phosphor-icons/react/ssr";
import {
  listGithubBranches,
  listGithubRepositories,
  type GithubRepository,
} from "@/lib/api/fleet-client";
import { requestErrorMessage } from "@/lib/api/live-request";
import { isSameRepository, splitRepository, validateBranchName } from "@/lib/git-branch";
import {
  SWITCHER_DIALOG_TITLE_CLASS,
  SWITCHER_LIST_TITLE_CLASS,
  SWITCHER_ROW_CLASS,
} from "@/components/shared/switcher-styles";

const REPO_DEFAULT_SENTINEL = "\u0000default";
const CUSTOM_BRANCH_SENTINEL = "\u0000custom";
const MAX_BRANCH_CONCURRENCY = 4;
const LOAD_MORE_TIMEOUT_MS = 15_000;

type DirectoryProps = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  workspace: string;
  selected: readonly DraftRepository[];
  mode: "draft" | "existing";
  onCommit: (next: readonly DraftRepository[]) => Promise<string | null> | string | null | void;
  onConnectionStatus?: (connected: boolean) => void;
};

type DirectoryState =
  | { kind: "loading" }
  | { kind: "ready"; connected: boolean; items: readonly GithubRepository[]; nextCursor: string | null }
  | { kind: "failed"; message: string };

/** Shared GitHub repository checklist dialog for New fleet and existing fleet Summary. */
export function RepositoryDirectoryDialog({
  open,
  onOpenChange,
  workspace,
  selected,
  mode,
  onCommit,
  onConnectionStatus,
}: DirectoryProps) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        aria-describedby={undefined}
        className="ph-no-capture ph-no-record"
      >
        <DialogTitle className={SWITCHER_DIALOG_TITLE_CLASS}>Choose repositories</DialogTitle>
        {open ? (
          <RepositoryDirectoryBody
            workspace={workspace}
            selected={selected}
            mode={mode}
            onCommit={onCommit}
            onConnectionStatus={onConnectionStatus}
            close={() => onOpenChange(false)}
          />
        ) : null}
      </DialogContent>
    </Dialog>
  );
}

function RepositoryDirectoryBody({
  workspace,
  selected,
  mode,
  onCommit,
  onConnectionStatus,
  close,
}: Omit<DirectoryProps, "open" | "onOpenChange"> & { close: () => void }) {
  const searchId = useId();
  const searchRef = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [checked, setChecked] = useState<readonly string[]>(() => selected.map((r) => r.repository));
  const [directory, setDirectory] = useState<DirectoryState>({ kind: "loading" });
  const [loadingMore, setLoadingMore] = useState(false);
  const [confirmedRemoval, setConfirmedRemoval] = useState(false);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [reloadNonce, setReloadNonce] = useState(0);
  const loadMoreController = useRef<AbortController | null>(null);

  useEffect(() => {
    loadMoreController.current?.abort();
    loadMoreController.current = null;
    const controller = new AbortController();
    const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(LOAD_MORE_TIMEOUT_MS)]);
    setDirectory({ kind: "loading" });
    void listGithubRepositories(workspace, {}, signal)
      .then((page) => {
        onConnectionStatus?.(page.connected);
        setDirectory({
          kind: "ready",
          connected: page.connected,
          items: page.items,
          nextCursor: page.next_cursor,
        });
      })
      .catch((cause: unknown) => {
        if (controller.signal.aborted) return;
        setDirectory({ kind: "failed", message: requestErrorMessage(cause) });
      });
    return () => {
      controller.abort();
      loadMoreController.current?.abort();
      loadMoreController.current = null;
    };
  }, [workspace, reloadNonce, onConnectionStatus]);

  const options = useMemo(() => {
    const seen = new Set<string>();
    const merged: string[] = [];
    const push = (fullName: string) => {
      const key = fullName.toLowerCase();
      if (seen.has(key)) return;
      seen.add(key);
      merged.push(fullName);
    };
    for (const repo of selected) push(repo.repository);
    if (directory.kind === "ready" && directory.connected) {
      for (const item of directory.items) push(item.full_name);
    }
    return merged;
  }, [selected, directory]);

  const needle = query.trim().toLowerCase();
  const visible = useMemo(
    () => (needle ? options.filter((name) => name.toLowerCase().includes(needle)) : options),
    [options, needle],
  );

  const removed = useMemo(
    () =>
      selected
        .filter((repo) => !checked.some((name) => isSameRepository(name, repo.repository)))
        .map((repo) => repo.repository),
    [selected, checked],
  );

  const toggle = (name: string) => {
    setConfirmedRemoval(false);
    setSaveError(null);
    setChecked((current) =>
      current.some((item) => isSameRepository(item, name))
        ? current.filter((item) => !isSameRepository(item, name))
        : [...current, name],
    );
  };

  const loadMore = (cursor: string, existing: readonly GithubRepository[]) => {
    loadMoreController.current?.abort();
    const controller = new AbortController();
    loadMoreController.current = controller;
    const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(LOAD_MORE_TIMEOUT_MS)]);
    setLoadingMore(true);
    void listGithubRepositories(workspace, { cursor }, signal)
      .then((page) => {
        setDirectory({
          kind: "ready",
          connected: page.connected,
          items: [...existing, ...page.items],
          nextCursor: page.next_cursor,
        });
      })
      .catch((cause: unknown) => {
        if (controller.signal.aborted) return;
        setSaveError(requestErrorMessage(cause));
      })
      .finally(() => {
        if (loadMoreController.current === controller) {
          loadMoreController.current = null;
          setLoadingMore(false);
        }
      });
  };

  const onSearchKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing) return;
    if (event.key !== "Enter" && event.key !== "ArrowDown") return;
    event.preventDefault();
    const form = event.currentTarget.form;
    const first = form?.querySelector<HTMLInputElement>('input[type="checkbox"]');
    first?.focus();
  };

  const onCheckboxKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const boxes = Array.from(
      event.currentTarget.ownerDocument.querySelectorAll<HTMLInputElement>('input[name="repositories"]'),
    );
    const index = boxes.indexOf(event.currentTarget);
    event.preventDefault();
    if (event.key === "ArrowDown") {
      boxes[(index + 1) % boxes.length]?.focus();
    } else if (index === 0) {
      searchRef.current?.focus();
    } else {
      boxes[index - 1]?.focus();
    }
  };

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (saving) return;
    if (mode === "existing" && removed.length > 0 && !confirmedRemoval) {
      setConfirmedRemoval(true);
      return;
    }
    const next: DraftRepository[] = checked.map((name) => {
      const existing = selected.find((repo) => isSameRepository(repo.repository, name));
      return existing ?? { provider: "github", repository: name, base_branch: null };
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

  const disconnected = directory.kind === "ready" && !directory.connected;
  const showSearch = directory.kind === "ready" && directory.connected;
  const nextPage =
    directory.kind === "ready" && directory.nextCursor
      ? { cursor: directory.nextCursor, items: directory.items }
      : null;

  return (
    <form className="flex flex-col" onSubmit={(event) => { void submit(event); }}>
      {disconnected ? (
        <div className="mb-md space-y-sm text-label text-muted-foreground">
          <p>Connect GitHub to choose repositories.</p>
          <Button asChild variant="link" size="sm" className="h-auto px-0 text-pulse">
            <Link href="/settings/apps#app-github" onClick={close}>
              Open Apps &amp; tools
            </Link>
          </Button>
        </div>
      ) : null}

      {showSearch ? (
        <Input
          ref={searchRef}
          id={searchId}
          type="search"
          autoComplete="off"
          aria-label="Search GitHub repositories"
          placeholder="Search GitHub repositories"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          onKeyDown={onSearchKeyDown}
        />
      ) : null}

      {directory.kind === "loading" ? (
        <div className="mt-md py-md">
          <Spinner size="sm" label="Loading repositories…" />
        </div>
      ) : null}

      {directory.kind === "failed" ? (
        <Alert variant="warning" className="mt-md block text-label">
          <p>{directory.message}</p>
          <Button
            type="button"
            variant="outline"
            size="compact"
            className="mt-sm"
            onClick={() => setReloadNonce((n) => n + 1)}
          >
            Try again
          </Button>
        </Alert>
      ) : null}

      {options.length > 0 ? (
        <ul
          aria-label="GitHub repositories"
          className="mt-md max-h-[min(50dvh,18rem)] list-none overflow-y-auto p-0.5"
        >
          {visible.map((name) => {
            const isChecked = checked.some((item) => isSameRepository(item, name));
            return (
              <li key={name}>
                <label className={cn(SWITCHER_ROW_CLASS, "cursor-pointer wrap-anywhere")}>
                  <input
                    type="checkbox"
                    name="repositories"
                    value={name}
                    checked={isChecked}
                    onChange={() => toggle(name)}
                    onKeyDown={onCheckboxKeyDown}
                    className="size-4 shrink-0 accent-primary"
                  />
                  <span className="min-w-0 flex-1">{name}</span>
                </label>
              </li>
            );
          })}
        </ul>
      ) : directory.kind === "ready" && directory.connected ? (
        <output className="mt-md block text-label text-muted-foreground">
          No repositories available for this GitHub installation.
        </output>
      ) : null}

      {showSearch && options.length > 0 && visible.length === 0 ? (
        <output className="mt-md block text-label text-muted-foreground">
          No matching repositories.
        </output>
      ) : null}

      {nextPage ? (
        <Button
          type="button"
          variant="ghost"
          size="compact"
          disabled={loadingMore}
          className="mt-sm self-start"
          onClick={() => loadMore(nextPage.cursor, nextPage.items)}
        >
          {loadingMore ? "Loading more…" : "Load more repositories"}
        </Button>
      ) : null}

      {confirmedRemoval && removed.length > 0 ? (
        <p role="alert" className="mt-md text-label text-attention">
          Future runs of this fleet will skip {removed.join(", ")}. Work in progress keeps its
          checkout.
        </p>
      ) : null}

      {saveError ? (
        <Alert variant="destructive" className="mt-md text-label">
          {saveError}
        </Alert>
      ) : null}

      {options.length > 0 ? (
        <DialogFooter className="pt-md">
          <Button type="submit" disabled={saving} aria-busy={saving || undefined}>
            {saving ? <Spinner size="sm" aria-hidden="true" /> : null}
            {confirmedRemoval ? "Confirm removal" : "Done"}
          </Button>
        </DialogFooter>
      ) : null}
    </form>
  );
}

type BranchesProps = {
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
}: BranchesProps) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        aria-describedby={undefined}
        className="ph-no-capture ph-no-record"
      >
        <DialogTitle className={SWITCHER_LIST_TITLE_CLASS}>Configure branches</DialogTitle>
        {open ? (
          <ConfigureBranchesBody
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
}: Omit<BranchesProps, "open" | "onOpenChange"> & { close: () => void }) {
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

  useEffect(() => {
    const controller = new AbortController();
    const queue = repositories.map((repo) => repo.repository);

    async function worker() {
      for (let repoName = queue.shift(); repoName !== undefined; repoName = queue.shift()) {
        const split = splitRepository(repoName);
        if (!split) continue;
        try {
          const page = await listGithubBranches(
            workspace,
            split.owner,
            split.name,
            undefined,
            controller.signal,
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
  }, [workspace, repositories]);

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
        {rows.map((row, index) => {
          const fetched = branchesByRepo[row.repository] ?? [];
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
            <div
              key={row.repository}
              className="grid min-h-11 grid-cols-[minmax(0,1fr)_minmax(0,40%)] items-center gap-sm py-xs text-label max-summary:grid-cols-[minmax(0,1fr)_fit-content(48%)]"
            >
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
                      updateRow(index, {
                        customMode: true,
                        customInput: row.base,
                        error: null,
                      });
                      requestAnimationFrame(() => {
                        document.getElementById(`${baseId}-custom-${index}`)?.focus();
                      });
                    } else if (value === REPO_DEFAULT_SENTINEL) {
                      updateRow(index, { base: "", customMode: false, error: null });
                    } else {
                      updateRow(index, { base: value, customMode: false, error: null });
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
                      updateRow(index, {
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
        })}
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
