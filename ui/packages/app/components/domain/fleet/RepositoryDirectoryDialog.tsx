"use client";

import type { DraftRepository } from "./new-fleet-drafts";
import type { FormEvent } from "react";
import { ConfigureBranchesDialog } from "./ConfigureBranchesDialog";
import { RepositoryChoices, navigateDirectory } from "./RepositoryChoices";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import Link from "next/link";
import {
  Alert, Button, Dialog, DialogContent, DialogFooter, DialogTitle, Input, Spinner, cn,
} from "@agentsfleet/design-system";
import { listGithubRepositories, type GithubRepositoriesPage } from "@/lib/api/fleet-client";
import { requestErrorMessage } from "@/lib/api/live-request";
import { appsSettingsHref } from "@/lib/apps/completion";
import { isSameRepository, repositorySelectionProblem } from "@/lib/git-branch";
import { SWITCHER_DIALOG_CLASS, SWITCHER_DIALOG_TITLE_CLASS } from "@/components/shared/switcher-styles";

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
      <DialogContent aria-describedby={undefined} className={cn(SWITCHER_DIALOG_CLASS, "flex h-[25rem] flex-col data-[state=open]:animate-none [&_button]:transform-none!")}>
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
        controller.signal.throwIfAborted();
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
  const connected = directory.kind === "ready" && directory.connected;
  const showSearch = directory.kind === "loading" || connected || selected.length > 0;
  const hasAnyRepositories = options.length > 0 || (connected && directory.items.length > 0);
  const page = needle ? searchResults : directory.kind === "ready" ? directory : null;

  const cursor = page?.next_cursor;
  return (
    <>
    <form className="flex min-h-0 flex-1 flex-col" onSubmit={(event) => { void submit(event); }}>
      {showSearch ? (
        <Input
          ref={searchRef}
          id={`${baseId}-search`}
          type="search"
          autoComplete="off"
          autoCapitalize="none"
          spellCheck={false}
          aria-label="Search GitHub repositories"
          placeholder="Search GitHub repositories"
          value={query}
          onKeyDown={event => navigateDirectory(event, searchRef.current, null)}
          onChange={(event) => { setSearchResults(null); setSaveError(null); setQuery(event.target.value); }}
        />
      ) : null}

      <div className="mt-lg min-h-14 flex-1 overflow-y-auto overscroll-contain p-0.5">
        {disconnected ? (
          <div className="space-y-sm text-label text-muted-foreground">
            <p>Connect GitHub to choose repositories.</p>
            <Button asChild variant="link" size="sm" className="h-auto px-0 text-pulse">
              <Link href={appsSettingsHref(workspace, "app-github")} onClick={close}>Open Apps &amp; tools</Link>
            </Button>
          </div>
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
          <RepositoryChoices baseId={baseId} visible={visible} checked={checked} disabled={saving || stale}
            search={searchRef} toggle={toggle} />
        ) : directory.kind === "ready" && directory.connected && !hasAnyRepositories ? (
          <output className="mt-md block text-label text-muted-foreground">
            No repositories available for this GitHub installation.
          </output>
        ) : null}

        {directory.kind === "loading" ? (
          <div className="flex min-h-11 items-center px-lg"><Spinner size="sm" label="Loading repositories…" /></div>
        ) : null}

        {searching ? (
          <div className="mt-sm"><Spinner size="sm" label="Searching repositories…" /></div>
        ) : null}

        {showSearch && directory.kind !== "loading" && !searching && hasAnyRepositories && visible.length === 0 ? (
          <output className="mt-md block text-label text-muted-foreground">No matching repositories.</output>
        ) : null}

        {page && cursor && !searching ? (
          <Button type="button" variant="ghost" size="compact" disabled={loadingMore} className="mt-sm"
            onClick={() => loadMore(page, cursor)}>
            {loadingMore ? "Loading more…" : "Load more repositories"}
          </Button>
        ) : null}
      </div>

      {confirmedRemoval && removed.length > 0 ? (
        <p role="alert" className="mt-md text-label text-attention">
          Future runs of this fleet will skip {removed.join(", ")}. Work in progress keeps its checkout.
        </p>
      ) : null}

      {(problem || saveError) && <Alert variant="destructive" className="mt-md wrap-anywhere text-label">{problem ?? saveError}</Alert>}

      {stale && !saving ? (
        <DialogFooter className="flex-wrap items-center pt-lg">
          <output className="text-label">Saved checkouts changed.</output>
          <Button type="button" onClick={() => {
            setOpened(selected);
            setChecked(selected.map(repo => repo.repository));
            setBranches(selected);
            setConfirmed(null);
            setSaveError(null);
          }}>Review saved repositories</Button>
        </DialogFooter>
      ) : (
        <DialogFooter className="flex-wrap items-center pt-lg">
          <span aria-live="polite" className="mr-auto text-label tabular-nums text-muted-foreground">
            {saving ? "Saving…" : `${checked.length} selected`}
          </span>
          {mode === "existing" && <Button type="button" variant="ghost"
            className={checked.length ? undefined : "invisible"} disabled={saving || !!problem || !checked.length}
            aria-haspopup="dialog" onClick={() => setConfiguring(true)}>Configure branches</Button>}
          <Button type="submit" className="transition-none!"
            disabled={!hasAnyRepositories || saving || !!problem || (mode === "existing" && !selected.length && !checked.length)}
            aria-busy={saving || undefined}>
            {confirmedRemoval ? "Confirm removal" : "Done"}
          </Button>
        </DialogFooter>
      )}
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
