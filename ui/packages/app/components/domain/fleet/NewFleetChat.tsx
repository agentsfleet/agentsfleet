"use client";

import { splitRepository } from "@/lib/git-branch";
import type { ThreadMessage } from "@assistant-ui/react";
import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import Link from "next/link";
import {
  AssistantRuntimeProvider,
  ThreadPrimitive,
  useAui,
  useAuiState,
  useExternalStoreRuntime,
} from "@assistant-ui/react";
import {
  CaretDownIcon,
  FolderSimpleIcon,
  GitBranchIcon,
  GitPullRequestIcon,
  TerminalWindowIcon,
  UsersIcon,
} from "@phosphor-icons/react/ssr";
import { Alert, Button, PageTitle, WatchSky } from "@agentsfleet/design-system";
import starters from "@/public/fleet-starters.json" with { type: "json" };
import { runtimeModelLabel } from "@/lib/api/workspace-models";
import { RouteLoading } from "@/components/layout/RouteLoading";
import { ChatThread } from "../shared/chat/ChatThread";
import { SteerComposer } from "../conversation/composer/SteerComposer";
import { FleetModelContext, type FleetModelChoice } from "../models/FleetModelContext";
import { useNewFleetModels } from "./use-new-fleet-models";
import { useFleetCreation } from "./useFleetCreation";
import { FileAttachmentAdapter, messageFiles } from "@/lib/api/message-files";
import { appsSettingsHref } from "@/lib/connectors/completion";
import { useCurrentUser } from "@/lib/auth/client";
import { draftKey, EMPTY_DRAFT, newFleetDrafts, type DraftRepository } from "./new-fleet-drafts";
import { ConfigureBranchesDialog, RepositoryDirectoryDialog } from "./RepositoryDialogs";

const STARTERS: readonly { title: string; prompt: string }[] = starters;
const NO_MESSAGES: readonly ThreadMessage[] = [];
const NAVIGATION_RECOVERY_MS = 5_000;
const WORKSPACE_DEFAULT = { ref: "@workspace-default", label: "Default model" };
const ignore = (): void => undefined;

const serverDraftSnapshot = () => EMPTY_DRAFT;

/** New fleet: the first message creates the fleet and its first turn, then the page becomes that fleet's chat. */
export function NewFleetChat({ account, workspace }: { account: string; workspace: string }) {
  const {isLoaded, isSignedIn, userId} = useCurrentUser();
  if (!isLoaded || !isSignedIn || !userId) return <RouteLoading label="Loading new fleet" />;
  // Recreate the composer too: the runtime owns text, files and failed sends.
  return <OwnedNewFleet key={JSON.stringify([account, userId])} account={account} viewer={userId} workspace={workspace} />;
}

function OwnedNewFleet({account, viewer, workspace}: {account: string; viewer: string; workspace: string}) {
  const key = draftKey(account, viewer, workspace);
  const { models, loading, error, open } = useNewFleetModels(workspace);
  const readDraft = useCallback(() => newFleetDrafts.read(key), [key]);
  const draft = useSyncExternalStore(
    useCallback((listener) => newFleetDrafts.subscribe(key, listener), [key]),
    readDraft,
    serverDraftSnapshot,
  );
  const [repoDialogOpen, setRepoDialogOpen] = useState(false);
  const [branchDialogOpen, setBranchDialogOpen] = useState(false);
  const [githubStatus, setGithubStatus] = useState<{ workspace: string; connected: boolean } | null>(null);
  const githubConnected = githubStatus?.workspace === workspace ? githubStatus.connected : null;
  const handleConnectionStatus = useCallback(
    (connected: boolean) => setGithubStatus({ workspace, connected }),
    [workspace],
  );
  const [announcement, setAnnouncement] = useState("");
  const defaultModel = models.find((model) => model.is_default && model.eligibility.runtime);
  const handleCreated = useCallback((createdWorkspace: string) => {
    newFleetDrafts.clear(draftKey(account, viewer, createdWorkspace));
  }, [account, viewer]);
  useEffect(() => {
    setRepoDialogOpen(false);
    setBranchDialogOpen(false);
  }, [workspace]);
  const creation = useFleetCreation(workspace, draft.model, {
    repositories: draft.repositories,
    githubDisconnected: githubConnected === false,
    onCreated: handleCreated,
  });
  const [recoveryHref, setRecoveryHref] = useState<string | null>(null);
  const { destination } = creation;
  const visibleRecoveryHref = destination && recoveryHref === destination ? recoveryHref : null;
  useEffect(() => {
    if (!destination) return;
    const timer = window.setTimeout(() => setRecoveryHref(destination), NAVIGATION_RECOVERY_MS);
    return () => window.clearTimeout(timer);
  }, [destination]);

  const choice = useMemo<FleetModelChoice>(
    () => ({
      models,
      selected: draft.model ?? WORKSPACE_DEFAULT.ref,
      label: draft.model === null ? WORKSPACE_DEFAULT.label : runtimeModelLabel(models, draft.model),
      defaultOption: {
        ...WORKSPACE_DEFAULT,
        modelRef: defaultModel?.ref,
        label: defaultModel ? `${WORKSPACE_DEFAULT.label} · ${defaultModel.label}` : WORKSPACE_DEFAULT.label,
      },
      changing: false,
      loading,
      error,
      open,
      select: (ref) => newFleetDrafts.setModel(key, ref === WORKSPACE_DEFAULT.ref ? null : ref),
    }),
    [models, draft.model, defaultModel, loading, error, open, key],
  );

  const attachments = useMemo(() => FileAttachmentAdapter.forComposer(), []);
  const adapter = useMemo(
    () => ({
      messages: NO_MESSAGES,
      isRunning: creation.creating,
      onNew: creation.onNew,
      adapters: { attachments },
    }),
    [creation.creating, creation.onNew, attachments],
  );
  const runtime = useExternalStoreRuntime(adapter);

  const commitRepositories = useCallback(
    (next: readonly DraftRepository[]) => {
      newFleetDrafts.setRepositories(key, next);
      setAnnouncement("Repository selection updated.");
      return null;
    },
    [key],
  );

  const commitBranches = useCallback(
    (next: readonly DraftRepository[]) => {
      newFleetDrafts.setRepositories(key, next);
      setAnnouncement("Base branches updated.");
      return null;
    },
    [key],
  );

  const repoBar = (
    <DraftRepositoryBar
      repositories={draft.repositories}
      onChooseRepos={() => setRepoDialogOpen(true)}
      onConfigureBranches={() => setBranchDialogOpen(true)}
    />
  );

  // The marker gives New fleet the fleet chat's edge-to-edge canvas (`app/globals.css`).
  return (
    <AssistantRuntimeProvider runtime={runtime}>
      <FleetModelContext value={choice}>
        <NewFleetDraftSync storageKey={key} creating={creation.creating} />
        {creation.creating ? (
          <RouteLoading label="Starting your fleet…">
            {visibleRecoveryHref ? (
              <Button asChild variant="outline">
                <a href={visibleRecoveryHref}>Open fleet conversation</a>
              </Button>
            ) : null}
          </RouteLoading>
        ) : null}
        <div data-fleet-workspace hidden={creation.creating} className="flex min-h-0 flex-1 flex-col [@media(max-height:480px)]:[--new-fleet-input-height:var(--chat-input-height)]">
          <ChatThread
            label="New fleet"
            centered
            footer={
              <>
                {creation.error && !creation.pending.length ? (
                  <Alert variant="destructive" className="mb-md flex flex-wrap items-center gap-sm">
                    <span>{creation.error}</span>
                    {githubConnected === false && draft.repositories.length > 0 ? (
                      <Button asChild variant="link" size="sm" className="h-auto px-0 text-pulse">
                        <Link href={appsSettingsHref(workspace, "app-github")}>Open Apps &amp; tools</Link>
                      </Button>
                    ) : null}
                  </Alert>
                ) : null}
                <SteerComposer
                  creating
                  beforeComposer={repoBar}
                  modelLabel={choice.label}
                  pending={creation.pending}
                  onResend={creation.resend}
                  heldFilesFor={creation.heldFilesFor}
                  onDismiss={creation.dismiss}
                  onRestored={ignore}
                  onDraft={ignore}
                  sendError={creation.error}
                />
                <div className="mt-5 flex w-full flex-wrap justify-start gap-lg summary:justify-center">
                  {STARTERS.map(({ title, prompt }, index) => (
                    <ThreadPrimitive.Suggestion key={title} prompt={prompt} send={false} asChild>
                      <Button
                        variant="outline"
                        size="compact"
                        wrap
                        disabled={creation.creating}
                        className="rounded-full bg-transparent px-xl text-eyebrow font-semibold text-muted-foreground"
                      >
                        {index === 0 ? (
                          <TerminalWindowIcon size={16} />
                        ) : index === 1 ? (
                          <GitPullRequestIcon size={16} />
                        ) : (
                          <UsersIcon size={16} />
                        )}
                        {title}
                      </Button>
                    </ThreadPrimitive.Suggestion>
                  ))}
                </div>
                <output className="sr-only" aria-live="polite">
                  {announcement}
                </output>
              </>
            }
          >
            <NewFleetIntro />
          </ChatThread>
        </div>
        <RepositoryDirectoryDialog
          open={repoDialogOpen}
          onOpenChange={setRepoDialogOpen}
          workspace={workspace}
          selected={draft.repositories}
          mode="draft"
          onCommit={commitRepositories}
          onConnectionStatus={handleConnectionStatus}
        />
        <ConfigureBranchesDialog
          open={branchDialogOpen}
          onOpenChange={setBranchDialogOpen}
          workspace={workspace}
          repositories={draft.repositories}
          onCommit={commitBranches}
        />
      </FleetModelContext>
    </AssistantRuntimeProvider>
  );
}

/** Flush narrow repository bar sitting directly atop the New fleet composer frame. */
function DraftRepositoryBar({
  repositories,
  onChooseRepos,
  onConfigureBranches,
}: {
  repositories: readonly DraftRepository[];
  onChooseRepos: () => void;
  onConfigureBranches: () => void;
}) {
  const first = repositories[0]?.repository;
  const parts = first && splitRepository(first);
  const label = first ?? "Choose repositories";
  const names = repositories.map((repo) => repo.repository).join(", ");
  const extraCount = repositories.length > 1 ? repositories.length - 1 : 0;

  return (
    <div
      data-composer-part="repositories"
      className="-mb-[var(--radius-lg,22px)] flex min-w-0 items-center gap-sm rounded-t-lg border border-b-0 border-border bg-muted/60 px-md pt-[3px] pb-[var(--radius-lg,22px)] text-muted-foreground max-summary:px-sm"
    >
      <Button
        type="button"
        variant="ghost"
        size="compact"
        aria-haspopup="dialog"
        title={names || label}
        aria-label={`Choose repositories${names ? `, selected ${names}` : ""}`}
        onClick={onChooseRepos}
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
      {repositories.length > 0 ? (
        <Button
          type="button"
          variant="ghost"
          size="compact"
          aria-haspopup="dialog"
          aria-label="Configure branches"
          onClick={onConfigureBranches}
          className="min-h-9 shrink-0 gap-1.5 rounded-sm px-md text-label font-medium text-muted-foreground hover:bg-muted hover:text-foreground max-summary:min-h-11 max-summary:gap-sm max-summary:px-1.5 pointer-coarse:min-h-11"
        >
          <GitBranchIcon size={16} className="shrink-0" aria-hidden="true" />
          <span className="max-summary:hidden">Configure branches</span>
          <span className="hidden max-summary:inline">Branches</span>
        </Button>
      ) : null}
    </div>
  );
}

/** Keeps composer text and attachments synced with the per-workspace draft store. */
function NewFleetDraftSync({ storageKey, creating }: { storageKey: string; creating: boolean }) {
  const aui = useAui();
  const auiRef = useRef(aui);
  auiRef.current = aui;
  const text = useAuiState((state) => state.composer.text);
  const attachments = useAuiState((state) => state.composer.attachments);
  const pendingTextRestore = useRef<string | null>(null);
  const restoringAttachments = useRef(false);
  const lastWorkspace = useRef<string | null>(null);
  const attachmentQueue = useRef<Promise<void>>(Promise.resolve());

  useEffect(() => {
    const controller = new AbortController();
    const saved = newFleetDrafts.read(storageKey);
    const composer = auiRef.current.composer();
    const switchedWorkspace = lastWorkspace.current !== null && lastWorkspace.current !== storageKey;
    lastWorkspace.current = storageKey;
    pendingTextRestore.current = saved.text;
    composer.setText(saved.text);
    if (!switchedWorkspace && saved.files.length === 0) {
      restoringAttachments.current = false;
      return () => controller.abort();
    }
    restoringAttachments.current = true;
    attachmentQueue.current = attachmentQueue.current.then(async () => {
      const isAborted = () => controller.signal.aborted;
      try {
        if (isAborted()) return;
        await composer.clearAttachments();
        for (const file of saved.files) {
          if (isAborted()) return;
          await composer.addAttachment(file);
        }
      } catch {
        // Attachment restoration is best-effort; keep text and repository drafts intact.
      } finally {
        if (!isAborted()) restoringAttachments.current = false;
      }
    });
    return () => {
      controller.abort();
    };
  }, [storageKey]);

  useEffect(() => {
    if (creating) return;
    if (pendingTextRestore.current !== null) {
      if (text === pendingTextRestore.current) pendingTextRestore.current = null;
      return;
    }
    newFleetDrafts.setText(storageKey, text);
  }, [storageKey, text, creating]);

  useEffect(() => {
    if (restoringAttachments.current || creating) return;
    newFleetDrafts.setFiles(storageKey, messageFiles({ attachments }));
  }, [storageKey, attachments, creating]);

  return null;
}

function NewFleetIntro() {
  return (
    <div role="log" aria-live="off" className="mx-auto flex w-full flex-1 flex-col">
      <div className="content-entrance flex w-full flex-col items-center text-center">
        <WatchSky variant="fleet" />
        <PageTitle className="mb-lg text-new-fleet-title leading-new-fleet-title tracking-new-fleet-title">
          New fleet
        </PageTitle>
        <p className="text-new-fleet-description leading-label text-muted-foreground">
          What should your agents work on?
        </p>
      </div>
    </div>
  );
}
