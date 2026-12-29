"use client";

import { useCallback, useEffect, useState } from "react";
import Link from "next/link";
import { ArrowRightIcon, FolderSimpleIcon } from "@phosphor-icons/react/ssr";
import { Button } from "@agentsfleet/design-system";
import { listGithubRepositories, type GithubRepositoriesPage } from "@/lib/api/fleet-client";
import { requestErrorMessage } from "@/lib/api/live-request";
import { appsSettingsHref } from "@/lib/apps/completion";

type DirectoryState =
  | { kind: "loading" }
  | ({ kind: "ready" } & GithubRepositoriesPage)
  | { kind: "failed"; message: string };

export function RepositorySetupLink({workspace, connected, onClick}: {
  workspace: string;
  connected: boolean;
  onClick?: () => void;
}) {
  return (
    <Button asChild variant="link" size="compact" className="h-auto min-h-9 max-w-full gap-1.5 px-1.5 text-label text-pulse max-summary:min-h-11 pointer-coarse:min-h-11">
      <Link href={appsSettingsHref(workspace)} prefetch={false} onClick={onClick}>
        <FolderSimpleIcon size={16} aria-hidden="true" />
        <span className="min-w-0 whitespace-normal text-left">{connected ? "Manage repository access" : "Connect a repository provider"}</span>
        <ArrowRightIcon size={16} aria-hidden="true" />
      </Link>
    </Button>
  );
}

// Without saved choices the first page decides which action to show. The
// picker reuses it. Saved choices can open immediately and refresh on demand.
export function useRepositoryDirectory(workspace: string, open: boolean, saved: boolean, onConnectionStatus?: (connected: boolean) => void) {
  const [directory, setDirectory] = useState<DirectoryState>({kind: "loading"});
  const [revision, setRevision] = useState(0);
  const [interrupted, setInterrupted] = useState(false);
  const active = open || !saved;

  // A search or later page can discover that access was revoked after
  // editing began. Keep this editor mounted across the retry.
  const disconnect = useCallback((page: GithubRepositoriesPage) => {
    setInterrupted(true);
    onConnectionStatus?.(false);
    setDirectory({kind: "ready", ...page});
  }, [onConnectionStatus]);

  useEffect(() => {if (!open) setInterrupted(false);}, [open]);

  useEffect(() => {
    if (!active) return;
    const controller = new AbortController();
    setDirectory({kind: "loading"});
    void listGithubRepositories(workspace, {}, controller.signal)
      .then(page => {
        if (controller.signal.aborted) return;
        onConnectionStatus?.(page.connected);
        setDirectory({kind: "ready", ...page});
      })
      .catch((cause: unknown) => {
        if (!controller.signal.aborted) setDirectory({kind: "failed", message: requestErrorMessage(cause)});
      });
    return () => controller.abort();
  }, [active, workspace, revision, onConnectionStatus]);

  return {directory, setDirectory, interrupted, disconnect, retry: () => setRevision(current => current + 1)};
}
