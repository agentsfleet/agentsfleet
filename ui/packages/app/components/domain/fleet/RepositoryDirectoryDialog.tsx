"use client";

import type { DraftRepository } from "./new-fleet-drafts";
import type { FormEvent, KeyboardEvent } from "react";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import Link from "next/link";
import {
  Alert, Button, Checkbox, Dialog, DialogContent, DialogFooter, DialogTitle, Input, Spinner, cn,
} from "@agentsfleet/design-system";
import { listGithubRepositories, type GithubRepository } from "@/lib/api/fleet-client";
import { requestErrorMessage } from "@/lib/api/live-request";
import { appsSettingsHref } from "@/lib/connectors/completion";
import { isSameRepository } from "@/lib/git-branch";
import { SWITCHER_DIALOG_TITLE_CLASS, SWITCHER_ROW_CLASS } from "@/components/shared/switcher-styles";

const DIRECTORY_TIMEOUT_MS = 15_000;
const SEARCH_DEBOUNCE_MS = 200;

export type RepositoryDirectoryProps = {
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
  open, onOpenChange, workspace, selected, mode, onCommit, onConnectionStatus,
}: RepositoryDirectoryProps) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent aria-describedby={undefined} className="ph-no-capture ph-no-record">
        <DialogTitle className={SWITCHER_DIALOG_TITLE_CLASS}>Choose repositories</DialogTitle>
        {open ? (
          <RepositoryDirectoryBody
            key={workspace}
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
  workspace, selected, mode, onCommit, onConnectionStatus, close,
}: Omit<RepositoryDirectoryProps, "open" | "onOpenChange"> & { close: () => void }) {
  const baseId = useId();
  const searchRef = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [checked, setChecked] = useState<readonly string[]>(() => selected.map((r) => r.repository));
  const [directory, setDirectory] = useState<DirectoryState>({ kind: "loading" });
  const [serverHasMore, setServerHasMore] = useState(false);
  const [searching, setSearching] = useState(false);
  const [searchResults, setSearchResults] = useState<readonly GithubRepository[] | null>(null);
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
    const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(DIRECTORY_TIMEOUT_MS)]);
    setDirectory({ kind: "loading" });
    setServerHasMore(false);
    setSearchResults(null);
    void listGithubRepositories(workspace, {}, signal)
      .then((page) => {
        onConnectionStatus?.(page.connected);
        setServerHasMore(page.next_cursor !== null);
        setDirectory({ kind: "ready", connected: page.connected, items: page.items, nextCursor: page.next_cursor });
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
          setSearchResults(page.items);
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
    () => mergeRepositoryOptions(selected, directory, searchResults),
    [selected, directory, searchResults],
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
    const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(DIRECTORY_TIMEOUT_MS)]);
    setLoadingMore(true);
    void listGithubRepositories(workspace, { cursor }, signal)
      .then((page) => {
        setServerHasMore(page.next_cursor !== null);
        setDirectory({ kind: "ready", connected: page.connected, items: [...existing, ...page.items], nextCursor: page.next_cursor });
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
      if (refusal) { setSaveError(refusal); return; }
      close();
    } catch (cause) {
      setSaveError(requestErrorMessage(cause));
    } finally {
      setSaving(false);
    }
  };

  const disconnected = directory.kind === "ready" && !directory.connected;
  const showSearch = directory.kind === "ready" && directory.connected;
  const hasAnyRepositories =
    options.length > 0 || (directory.kind === "ready" && directory.connected && directory.items.length > 0);
  const nextPage = !needle && directory.kind === "ready" && directory.nextCursor
    ? { cursor: directory.nextCursor, items: directory.items }
    : null;

  return (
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
          onChange={(event) => setQuery(event.target.value)}
          onKeyDown={onSearchKeyDown}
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
        <ul aria-label="GitHub repositories" className="mt-md max-h-[min(50dvh,18rem)] list-none overflow-y-auto p-0.5">
          {visible.map((name, index) => {
            const itemId = `${baseId}-repo-${index}`;
            const isChecked = checked.some((item) => isSameRepository(item, name));
            return (
              <li key={name}>
                <div className={cn(SWITCHER_ROW_CLASS, "py-0 wrap-anywhere")}>
                  <Checkbox
                    id={itemId}
                    data-repo-checkbox="true"
                    checked={isChecked}
                    onCheckedChange={() => toggle(name)}
                    onKeyDown={(event) => onCheckboxKeyDown(event, searchRef.current)}
                    className="shrink-0 data-[state=unchecked]:border-muted-foreground"
                  />
                  <label htmlFor={itemId} className="flex min-h-11 min-w-0 flex-1 cursor-pointer items-center py-xs">
                    {name}
                  </label>
                </div>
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

      {showSearch && !searching && hasAnyRepositories && visible.length === 0 ? (
        <output className="mt-md block text-label text-muted-foreground">No matching repositories.</output>
      ) : null}

      {nextPage ? (
        <Button type="button" variant="ghost" size="compact" disabled={loadingMore} className="mt-sm self-start"
          onClick={() => loadMore(nextPage.cursor, nextPage.items)}>
          {loadingMore ? "Loading more…" : "Load more repositories"}
        </Button>
      ) : null}

      {confirmedRemoval && removed.length > 0 ? (
        <p role="alert" className="mt-md text-label text-attention">
          Future runs of this fleet will skip {removed.join(", ")}. Work in progress keeps its checkout.
        </p>
      ) : null}

      {saveError ? <Alert variant="destructive" className="mt-md text-label">{saveError}</Alert> : null}

      {hasAnyRepositories ? (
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

function mergeRepositoryOptions(
  selected: readonly DraftRepository[],
  directory: DirectoryState,
  searchResults: readonly GithubRepository[] | null,
): readonly string[] {
  const seen = new Set<string>();
  const merged: string[] = [];
  const push = (fullName: string) => {
    const key = fullName.toLowerCase();
    if (seen.has(key)) return;
    seen.add(key);
    merged.push(fullName);
  };
  for (const repo of selected) push(repo.repository);
  const source = searchResults ?? (directory.kind === "ready" && directory.connected ? directory.items : null);
  if (source) {
    for (const item of source) push(item.full_name);
  }
  return merged;
}

function onSearchKeyDown(event: KeyboardEvent<HTMLInputElement>) {
  if (event.nativeEvent.isComposing) return;
  if (event.key !== "Enter" && event.key !== "ArrowDown") return;
  event.preventDefault();
  event.currentTarget.form?.querySelector<HTMLElement>('[data-repo-checkbox="true"]')?.focus();
}

function onCheckboxKeyDown(event: KeyboardEvent<HTMLButtonElement>, searchInput: HTMLInputElement | null) {
  if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
  const boxes = Array.from(event.currentTarget.ownerDocument.querySelectorAll<HTMLElement>('[data-repo-checkbox="true"]'));
  const index = boxes.indexOf(event.currentTarget);
  event.preventDefault();
  if (event.key === "ArrowDown") boxes[(index + 1) % boxes.length]?.focus();
  else if (index === 0) searchInput?.focus();
  else boxes[index - 1]?.focus();
}
