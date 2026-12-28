"use client";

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
  GitPullRequestIcon,
  TerminalWindowIcon,
  UsersIcon,
} from "@phosphor-icons/react/ssr";
import { Alert, Button, PageTitle, WatchSky } from "@agentsfleet/design-system";
import starters from "@/public/fleet-starters.json" with { type: "json" };
import { runtimeModelLabel } from "@/lib/api/workspace-models";
import { RouteLoading } from "@/components/layout/RouteLoading";
import { ChatThread } from "../shared/chat/ChatThread";
import { useSlowRequest } from "../shared/chat/use-slow-request";
import { SteerComposer } from "../conversation/composer/SteerComposer";
import { FleetModelContext, type FleetModelChoice } from "../models/FleetModelContext";
import { useNewFleetModels } from "./use-new-fleet-models";
import { useFleetCreation } from "./useFleetCreation";
import { FileAttachmentAdapter, messageFiles } from "@/lib/api/message-files";
import { appsSettingsHref } from "@/lib/apps/completion";
import { useCurrentUser } from "@/lib/auth/client";
import { draftKey, EMPTY_DRAFT, newFleetDrafts, type DraftRepository } from "./new-fleet-drafts";
import { DraftRepositoryBar } from "./DraftRepositoryBar";
// NewFleetChat is itself lazy. Suspending a second time here replaces the whole
// draft with the route spinner on the first click.
import { ConfigureBranchesDialog } from "./ConfigureBranchesDialog";
import { RepositoryDirectoryDialog } from "./RepositoryDirectoryDialog";

const STARTERS: readonly { title: string; prompt: string }[] = starters;
const NO_MESSAGES: readonly ThreadMessage[] = [];
const WORKSPACE_DEFAULT = { ref: "@workspace-default", label: "Default model" };
const MODEL_UNAVAILABLE = "The selected model is unavailable. Choose another model.";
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
  const { models, loading, error, open, refresh } = useNewFleetModels(workspace);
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
  const defaultModel = models.find((model) => model.is_default);
  const selectedModel = draft.model === null ? defaultModel : models.find(model => model.ref === draft.model);
  // An effort belongs to the model it was chosen for. When the workspace
  // default changes, a restored draft follows it without pinning the old model.
  const resolvingPreference = loading && draft.model === null && draft.effort !== undefined;
  const draftEffort = draft.effort?.modelRef === (draft.model ?? defaultModel?.ref) ? draft.effort : undefined;
  const modelUnavailable = selectedModel?.eligibility.runtime === false;
  const handleCreated = useCallback((createdWorkspace: string) => {
    newFleetDrafts.clear(draftKey(account, viewer, createdWorkspace));
  }, [account, viewer]);
  useEffect(() => {
    setRepoDialogOpen(false);
    setBranchDialogOpen(false);
  }, [workspace]);
  const creation = useFleetCreation(workspace, draftEffort?.modelRef ?? draft.model, {
    effort: draftEffort?.level,
    modelUnavailable: modelUnavailable || resolvingPreference,
    repositories: draft.repositories,
    githubDisconnected: githubConnected === false,
    onCreated: handleCreated,
    onValidationRefused: refresh,
  });
  const { destination } = creation;
  const slowCreate = useSlowRequest(creation.creating && destination === null);
  const slowOpen = useSlowRequest(destination !== null);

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
      changing: resolvingPreference,
      loading,
      error: error ?? (modelUnavailable ? MODEL_UNAVAILABLE : null),
      open,
      select: (ref) => newFleetDrafts.setModel(key, ref === WORKSPACE_DEFAULT.ref ? null : ref),
      effort: {
        override: draftEffort?.level,
        select: level => newFleetDrafts.setEffort(key, level && selectedModel ? {level, modelRef: selectedModel.ref} : undefined),
      },
    }),
    [models, draft.model, draftEffort, defaultModel, selectedModel, resolvingPreference, loading, error, modelUnavailable, open, key],
  );
  const attachments = useMemo(() => new FileAttachmentAdapter(), []);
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
            {slowCreate ? (
              <Button type="button" variant="outline" onClick={creation.cancel}>
                Cancel
              </Button>
            ) : null}
            {destination && slowOpen ? (
              <Button asChild variant="outline">
                <a href={destination}>Open fleet conversation</a>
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
        {repoDialogOpen && <RepositoryDirectoryDialog
          open
          onOpenChange={setRepoDialogOpen}
          workspace={workspace}
          selected={draft.repositories}
          mode="draft"
          onCommit={commitRepositories}
          onConnectionStatus={handleConnectionStatus}
        />}
        {branchDialogOpen && <ConfigureBranchesDialog
          open
          onOpenChange={setBranchDialogOpen}
          workspace={workspace}
          repositories={draft.repositories}
          onCommit={commitBranches}
        />}
      </FleetModelContext>
    </AssistantRuntimeProvider>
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
