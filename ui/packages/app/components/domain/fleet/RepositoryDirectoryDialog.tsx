"use client";

import { ConfigureBranchesDialog } from "./RepositoryDialogs";
import type { DraftRepository } from "./new-fleet-drafts";
import type { FormEvent, KeyboardEvent } from "react";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import Link from "next/link";
import {
  Alert, Button, Checkbox, Dialog, DialogContent, DialogFooter, DialogTitle, Input, Spinner, cn,
} from "@agentsfleet/design-system";
import { listGithubRepositories, type GithubRepositoriesPage } from "@/lib/api/fleet-client";
import { requestErrorMessage } from "@/lib/api/live-request";
import { appsSettingsHref } from "@/lib/connectors/completion";
import { isSameRepository, repositorySelectionProblem } from "@/lib/git-branch";
import { SWITCHER_DIALOG_CLASS, SWITCHER_DIALOG_TITLE_CLASS, SWITCHER_ROW_CLASS } from "@/components/shared/switcher-styles";

const DIRECTORY_TIMEOUT_MS = 15_000;
const SEARCH_DEBOUNCE_MS = 200;

export type RepositoryDirectoryProps = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  workspace: string;
  selected: readonly DraftRepository[];
  otherRepositories?: readonly string[];
  mode: "draft" | "existing";
  onCommit: (next: readonly DraftRepository[]) => Promise<string | null> | string | null | void;
  onConnectionStatus?: (connected: boolean) => void;
};

type DirectoryState =
  | { kind: "loading" }
  | ({ kind: "ready" } & GithubRepositoriesPage)
  | { kind: "failed"; message: string };

/** Shared GitHub repository checklist dialog for New fleet and existing fleet Summary. */
export function RepositoryDirectoryDialog({
  open, onOpenChange, ...props
}: RepositoryDirectoryProps) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent aria-describedby={undefined} className={SWITCHER_DIALOG_CLASS}>
        <DialogTitle className={SWITCHER_DIALOG_TITLE_CLASS}>Choose repositories</DialogTitle>
        {open && <RepositoryDirectoryBody key={props.workspace} {...props} close={() => onOpenChange(false)} />}
      </DialogContent>
    </Dialog>
  );
}

function RepositoryDirectoryBody({
  workspace, selected, mode, onCommit, onConnectionStatus, close, otherRepositories = [],
}: Omit<RepositoryDirectoryProps, "open" | "onOpenChange"> & { close: () => void }) {
  const baseId = useId();
  const searchRef = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [checked, setChecked] = useState<readonly string[]>(() => selected.map((r) => r.repository));
  const [directory, setDirectory] = useState<DirectoryState>({ kind: "loading" });
  const serverHasMore = directory.kind === "ready" && directory.next_cursor !== null;
  const [searching, setSearching] = useState(false);
  const [searchResults, setSearchResults] = useState<GithubRepositoriesPage | null>(null);
  const [searchPicks, setSearchPicks] = useState<readonly string[]>([]);
  const [loadingMore, setLoadingMore] = useState(false);
  const [configuring, setConfiguring] = useState(false);
  const [branches, setBranches] = useState(selected);
  // Keep the opened selection separate from edits. A stream refresh or a
  // partially accepted save must not turn a new row into an unchecked removal.
  const [opened, setOpened] = useState(selected);
  const stale = mode === "existing" && (opened.length !== selected.length || opened.some(row =>
    !selected.some(item => isSameRepository(row.repository, item.repository) && row.base_branch === item.base_branch)));
  const [confirmed, setConfirmed] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [reloadNonce, setReloadNonce] = useState(0);
  const loadMoreController = useRef<AbortController | null>(null);

  useEffect(() => {
    loadMoreController.current?.abort();
    loadMoreController.current = null;
    const controller = new AbortController();
    const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(DIRECTORY_TIMEOUT_MS)]);
    setDirectory({ kind: "loading" });
    setSearchResults(null);
    void listGithubRepositories(workspace, {}, signal)
      .then((page) => {
        onConnectionStatus?.(page.connected);
        setDirectory({ kind: "ready", ...page });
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

  useEffect(() => {
    loadMoreController.current?.abort();
    const trimmed = query.trim();
    if (!serverHasMore || !trimmed) {
      setSearchResults(null);
      setSearching(false);
      return;
    }
    const controller = new AbortController();
    setSearching(true);
    const timer = window.setTimeout(() => {
      const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(DIRECTORY_TIMEOUT_MS)]);
      void listGithubRepositories(workspace, { query: trimmed }, signal)
        .then((page) => {
          controller.signal.throwIfAborted();
          setSearchResults(page);
        })
        .catch((cause: unknown) => {
          if (!controller.signal.aborted) setSaveError(requestErrorMessage(cause));
        })
        .finally(() => {
          if (!controller.signal.aborted) setSearching(false);
        });
    }, SEARCH_DEBOUNCE_MS);
    return () => {
      window.clearTimeout(timer);
      controller.abort();
    };
  }, [workspace, query, serverHasMore]);

  const options = useMemo(
    () => mergeRepositoryOptions(selected, searchPicks, searchResults ?? (directory.kind === "ready" ? directory : null)),
    [selected, searchPicks, directory, searchResults],
  );
  const needle = query.trim().toLowerCase();
  const visible = useMemo(
    () => (needle ? options.filter((name) => name.toLowerCase().includes(needle)) : options),
    [options, needle],
  );
  const removed = useMemo(
    () => selected.filter((repo) => !checked.some((name) => isSameRepository(name, repo.repository))).map((repo) => repo.repository),
    [selected, checked],
  );

  const toggle = (name: string) => {
    setConfirmed(null);
    setSaveError(null);
    if (searchResults && !searchPicks.includes(name)) setSearchPicks([...searchPicks, name]);
    setChecked((current) =>
      current.some((item) => isSameRepository(item, name))
        ? current.filter((item) => !isSameRepository(item, name))
        : [...current, name],
    );
  };

  const loadMore = (source: GithubRepositoriesPage, cursor: string) => {
    loadMoreController.current?.abort();
    const controller = new AbortController();
    loadMoreController.current = controller;
    const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(DIRECTORY_TIMEOUT_MS)]);
    setLoadingMore(true);
    void listGithubRepositories(workspace, { cursor, query: query.trim() }, signal)
      .then((page) => {
        controller.signal.throwIfAborted();
        const next = {...page, items: [...source.items, ...page.items]};
        if (query.trim()) setSearchResults(next);
        else setDirectory({ kind: "ready", ...next });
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

  const problem = repositorySelectionProblem([...otherRepositories, ...checked]);
  const selection = checked.map((name): DraftRepository =>
    branches.find(repo => isSameRepository(repo.repository, name))
      ?? selected.find(repo => isSameRepository(repo.repository, name))
      ?? {provider: "github", repository: name, base_branch: null});
  const confirmedRemoval = confirmed === JSON.stringify(removed);
  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (saving || stale || problem) return;
    if (mode === "existing" && removed.length > 0 && !confirmedRemoval) {
      setConfirmed(JSON.stringify(removed));
      return;
    }
    setConfirmed(null);
    setSaving(true);
    setSaveError(null);
    try {
      const refusal = await onCommit(selection);
      if (refusal) { setSaveError(refusal); return; }
      close();
    } catch (cause) {
      setSaveError(requestErrorMessage(cause));
    } finally {
      setSaving(false);
    }
  };

  const disconnected = directory.kind === "ready" && !directory.connected;
  // With saved checkouts Radix would otherwise focus a checkbox before the directory resolves.
  const connected = directory.kind === "ready" && directory.connected;
  const showSearch = connected || selected.length > 0;
  const hasAnyRepositories = options.length > 0 || (connected && directory.items.length > 0);
  const page = needle ? searchResults : directory.kind === "ready" ? directory : null;

  const cursor = page?.next_cursor;
  return (
    <>
    <form className="flex flex-col" onSubmit={(event) => { void submit(event); }}>
      {disconnected ? (
        <div className="mb-md space-y-sm text-label text-muted-foreground">
          <p>Connect GitHub to choose repositories.</p>
          <Button asChild variant="link" size="sm" className="h-auto px-0 text-pulse">
            <Link href={appsSettingsHref(workspace, "app-github")} onClick={close}>Open Apps &amp; tools</Link>
          </Button>
        </div>
      ) : null}

      {showSearch ? (
        <Input
          ref={searchRef}
          id={`${baseId}-search`}
          type="search"
          autoComplete="off"
          aria-label="Search GitHub repositories"
          placeholder="Search GitHub repositories"
          value={query}
          onKeyDown={event => navigateDirectory(event, searchRef.current, null)}
          onChange={(event) => { setSearchResults(null); setSaveError(null); setQuery(event.target.value); }}
        />
      ) : null}

      {directory.kind === "loading" ? (
        <div className="mt-md py-md"><Spinner size="sm" label="Loading repositories…" /></div>
      ) : null}

      {directory.kind === "failed" ? (
        <Alert variant="warning" className="mt-md block text-label">
          <p>{directory.message}</p>
          <Button type="button" variant="outline" size="compact" className="mt-sm" onClick={() => setReloadNonce((n) => n + 1)}>
            Try again
          </Button>
        </Alert>
      ) : null}

      {options.length > 0 ? (
        <ul aria-label="GitHub repositories" className="mt-lg max-h-[min(50dvh,18rem)] list-none overflow-y-auto p-0.5">
          {visible.map((name, index) => {
            const itemId = `${baseId}-repo-${index}`;
            const isChecked = checked.some((item) => isSameRepository(item, name));
            return (
              <li key={name} className="relative flex items-center">
                <Checkbox
                  id={itemId}
                  data-repo-checkbox="true"
                  onKeyDown={event => navigateDirectory(event, searchRef.current, index)}
                  checked={isChecked}
                  disabled={saving || stale}
                  onCheckedChange={() => toggle(name)}
                  className="absolute left-lg size-4 rounded-xs data-[state=unchecked]:border-muted-foreground focus-visible:ring-0 focus-visible:ring-offset-0"
                />
                <label htmlFor={itemId} className={cn(SWITCHER_ROW_CLASS,
                  "w-full cursor-pointer wrap-anywhere py-sm pl-10 peer-focus:bg-muted peer-focus-visible:outline-2 peer-focus-visible:outline-foreground",
                )}>
                  {name}
                </label>
              </li>
            );
          })}
        </ul>
      ) : directory.kind === "ready" && directory.connected && !hasAnyRepositories ? (
        <output className="mt-md block text-label text-muted-foreground">
          No repositories available for this GitHub installation.
        </output>
      ) : null}

      {searching ? (
        <div className="mt-sm"><Spinner size="sm" label="Searching repositories…" /></div>
      ) : null}

      {showSearch && directory.kind !== "loading" && !searching && hasAnyRepositories && visible.length === 0 ? (
        <output className="mt-md block text-label text-muted-foreground">No matching repositories.</output>
      ) : null}

      {page && cursor && !searching ? (
        <Button type="button" variant="ghost" size="compact" disabled={loadingMore} className="mt-sm self-start"
          onClick={() => loadMore(page, cursor)}>
          {loadingMore ? "Loading more…" : "Load more repositories"}
        </Button>
      ) : null}

      {confirmedRemoval && removed.length > 0 ? (
        <p role="alert" className="mt-md text-label text-attention">
          Future runs of this fleet will skip {removed.join(", ")}. Work in progress keeps its checkout.
        </p>
      ) : null}

      {(problem || saveError) && <Alert variant="destructive" className="mt-md wrap-anywhere text-label">{problem ?? saveError}</Alert>}

      {stale && !saving ? (
        <DialogFooter className="items-center pt-lg">
          <output className="text-label">Saved checkouts changed.</output>
          <Button type="button" onClick={() => {
            setOpened(selected);
            setChecked(selected.map(repo => repo.repository));
            setBranches(selected);
            setConfirmed(null);
            setSaveError(null);
          }}>Review saved repositories</Button>
        </DialogFooter>
      ) : hasAnyRepositories ? (
        <DialogFooter className="items-center pt-lg">
          <span aria-live="polite" className="mr-auto text-label tabular-nums text-muted-foreground">{checked.length} selected</span>
          {mode === "existing" && checked.length > 0 && <Button type="button" variant="ghost"
            disabled={saving || !!problem} aria-haspopup="dialog" onClick={() => setConfiguring(true)}>Configure branches</Button>}
          <Button type="submit" disabled={saving || !!problem} aria-busy={saving || undefined}>
            {saving ? <Spinner size="sm" aria-hidden="true" /> : null}
            {confirmedRemoval ? "Confirm removal" : "Done"}
          </Button>
        </DialogFooter>
      ) : null}
    </form>
    {configuring && <ConfigureBranchesDialog open onOpenChange={setConfiguring} workspace={workspace}
      repositories={selection} onCommit={setBranches} />}
    </>
  );
}

function mergeRepositoryOptions(
  selected: readonly DraftRepository[],
  searchPicks: readonly string[],
  page: GithubRepositoriesPage | null,
): readonly string[] {
  const names = new Map<string, string>();
  const push = (name: string) => {
    const key = name.toLowerCase();
    if (!names.has(key)) names.set(key, name);
  };
  for (const repo of selected) push(repo.repository);
  if (page?.connected) for (const item of page.items) push(item.full_name);
  for (const name of searchPicks) push(name);
  return [...names.values()];
}

function navigateDirectory(event: KeyboardEvent<HTMLInputElement | HTMLButtonElement>, search: HTMLInputElement | null, index: number | null) {
  if (event.nativeEvent.isComposing) return;
  if (event.key !== "ArrowDown" && event.key !== "ArrowUp" && !(index === null && event.key === "Enter")) return;
  event.preventDefault();
  const boxes = event.currentTarget.form?.querySelectorAll<HTMLElement>('[data-repo-checkbox="true"]');
  const down = event.key !== "ArrowUp";
  const next = index === null ? boxes?.[down ? 0 : boxes.length - 1] : boxes?.[index + (down ? 1 : -1)];
  (next ?? search)?.focus();
}
