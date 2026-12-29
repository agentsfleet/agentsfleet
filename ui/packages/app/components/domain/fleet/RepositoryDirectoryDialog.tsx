"use client";

import type { DraftRepository } from "./new-fleet-drafts";
import type { FormEvent, ReactNode } from "react";
import { ConfigureBranchesDialog } from "./ConfigureBranchesDialog";
import { RepositoryChoices, navigateDirectory } from "./RepositoryChoices";
import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { RepositorySetupLink, useRepositoryDirectory } from "./RepositoryAccess";
import {
  Alert, Button, Dialog, DialogContent, DialogFooter, DialogTitle, Input, Spinner, cn,
} from "@agentsfleet/design-system";
import { listGithubRepositories, type GithubRepositoriesPage } from "@/lib/api/fleet-client";
import { requestErrorMessage } from "@/lib/api/live-request";
import { isSameRepository, repositorySelectionProblem } from "@/lib/git-branch";
import { SWITCHER_DIALOG_CLASS, SWITCHER_DIALOG_TITLE_CLASS } from "@/components/shared/switcher-styles";

const SEARCH_DEBOUNCE_MS = 200;

export type RepositoryDirectoryProps = {
  open: boolean;
  trigger?: (loading: boolean) => ReactNode;
  onOpenChange: (open: boolean) => void;
  workspace: string;
  selected: readonly DraftRepository[];
  otherRepositories?: readonly string[];
  mode: "draft" | "existing";
  onCommit: (next: readonly DraftRepository[]) => Promise<string | null> | string | null | void;
  onConnectionStatus?: (connected: boolean) => void;
};

/** Keep directory requests and cached choices scoped to the current workspace. */
export function RepositoryDirectoryDialog(props: RepositoryDirectoryProps) {
  return <Directory key={props.workspace} {...props} />;
}

type DirectoryRead = ReturnType<typeof useRepositoryDirectory>;

function Directory({open, onOpenChange, trigger, ...props}: RepositoryDirectoryProps) {
  const saved = props.selected.length > 0;
  const read = useRepositoryDirectory(props.workspace, open, saved, props.onConnectionStatus);
  const {directory} = read;
  const editing = saved || (open && read.interrupted);
  const empty = directory.kind === "ready" && (!directory.connected || (!directory.items.length && !directory.next_cursor));
  if (!editing && empty) return <RepositorySetupLink workspace={props.workspace} connected={directory.connected} />;
  if (!editing && directory.kind === "failed") return <DirectoryError message={directory.message} retry={read.retry} />;
  const loading = !editing && directory.kind === "loading";
  return <>
    {trigger?.(loading)}
    {open && !loading && <Dialog open onOpenChange={onOpenChange}>
      <DialogContent aria-describedby={undefined} className={cn(SWITCHER_DIALOG_CLASS, "flex h-[25rem] flex-col data-[state=open]:animate-none [&_button]:transform-none!")}>
        <DialogTitle className={SWITCHER_DIALOG_TITLE_CLASS}>Choose repositories</DialogTitle>
        <RepositoryDirectoryBody {...props} {...read} empty={empty} close={() => onOpenChange(false)} />
      </DialogContent>
    </Dialog>}
  </>;
}

function DirectoryError({message, retry}: {message: string; retry: () => void}) {
  return <Alert variant="warning" className="flex flex-wrap items-center gap-sm text-label">
    <p>{message}</p>
    <Button type="button" variant="outline" size="compact" onClick={retry}>Try again</Button>
  </Alert>;
}

function RepositoryDirectoryBody({
  workspace, selected, mode, onCommit, close, otherRepositories = [], directory, setDirectory, retry, empty, interrupted, disconnect,
}: Omit<RepositoryDirectoryProps, "open" | "onOpenChange"> & DirectoryRead & { close: () => void; empty: boolean }) {
  const baseId = useId();
  const searchRef = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [checked, setChecked] = useState<readonly string[]>(() => selected.map((r) => r.repository));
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
  const loadMoreController = useRef<AbortController | null>(null);

  useEffect(() => () => {
    loadMoreController.current?.abort();
    loadMoreController.current = null;
  }, []);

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
      void listGithubRepositories(workspace, { query: trimmed }, controller.signal)
        .then((page) => {
          controller.signal.throwIfAborted();
          if (!page.connected) return disconnect(page);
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
  }, [workspace, query, serverHasMore, disconnect]);

  const picks = interrupted ? checked : searchPicks;
  const options = useMemo(
    () => mergeRepositoryOptions(selected, picks, searchResults ?? (directory.kind === "ready" ? directory : null)),
    [selected, picks, directory, searchResults],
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

  const toggle = useCallback((name: string) => {
    setConfirmed(null);
    setSaveError(null);
    if (searchResults) setSearchPicks(current => current.includes(name) ? current : [...current, name]);
    setChecked((current) =>
      current.some((item) => isSameRepository(item, name))
        ? current.filter((item) => !isSameRepository(item, name))
        : [...current, name],
    );
  }, [searchResults]);

  const loadMore = (source: GithubRepositoriesPage, cursor: string) => {
    loadMoreController.current?.abort();
    const controller = new AbortController();
    loadMoreController.current = controller;
    setLoadingMore(true);
    void listGithubRepositories(workspace, { cursor, query: query.trim() }, controller.signal)
      .then((page) => {
        controller.signal.throwIfAborted();
        if (!page.connected) return disconnect(page);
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
  const connected = directory.kind === "ready" && directory.connected;
  const needsAccess = (!connected || empty) && selection.some(repo => !selected.some(item =>
    isSameRepository(item.repository, repo.repository) && item.base_branch === repo.base_branch));
  const confirmedRemoval = confirmed === JSON.stringify(removed);
  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (saving || stale || problem || needsAccess) return;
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

  const hasAnyRepositories = options.length > 0 || (connected && directory.items.length > 0);
  const page = needle ? searchResults : directory.kind === "ready" ? directory : null;

  const cursor = page?.next_cursor;
  return (
    <>
    <form className="flex min-h-0 flex-1 flex-col" onSubmit={(event) => { void submit(event); }}>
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

      <div className="mt-lg min-h-14 flex-1 overflow-y-auto overscroll-contain p-0.5">
        {empty && directory.kind === "ready" && <RepositorySetupLink workspace={workspace} connected={directory.connected} onClick={close} />}
        {empty && interrupted && <Button type="button" variant="outline" size="compact" onClick={retry}>Try again</Button>}
        {directory.kind === "failed" && <DirectoryError message={directory.message} retry={retry} />}

        {options.length > 0 ? (
          <RepositoryChoices baseId={baseId} visible={visible} checked={checked} disabled={saving || stale}
            search={searchRef} toggle={toggle} />
        ) : null}

        {directory.kind === "loading" ? (
          <div className="flex min-h-11 items-center px-lg"><Spinner size="sm" label="Loading repositories…" /></div>
        ) : null}

        {searching ? (
          <div className="mt-sm"><Spinner size="sm" label="Searching repositories…" /></div>
        ) : null}

        {directory.kind !== "loading" && !searching && hasAnyRepositories && visible.length === 0 ? (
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
            disabled={!hasAnyRepositories || saving || !!problem || needsAccess || (mode === "existing" && !selected.length && !checked.length)}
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
