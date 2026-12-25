"use client";

import type { ThreadMessage } from "@assistant-ui/react";
import { useEffect, useMemo, useState } from "react";
import { AssistantRuntimeProvider, ThreadPrimitive, useExternalStoreRuntime } from "@assistant-ui/react";
import { GitPullRequestIcon, TerminalWindowIcon, UsersIcon } from "@phosphor-icons/react/ssr";
import { Alert, Button, PageTitle, WatchSky } from "@agentsfleet/design-system";
import starters from "@/public/fleet-starters.json" with { type: "json" };
import { runtimeModelLabel } from "@/lib/api/workspace-models";
import { RouteLoading } from "@/components/layout/RouteLoading";
import { ChatThread } from "../shared/chat/ChatThread";
import { SteerComposer } from "../conversation/composer/SteerComposer";
import { FleetModelContext, type FleetModelChoice } from "../models/FleetModelContext";
import { useNewFleetModels } from "./use-new-fleet-models";
import { useFleetCreation } from "./useFleetCreation";
import { FileAttachmentAdapter } from "@/lib/api/message-files";

const STARTERS: readonly {title: string; prompt: string}[] = starters;
const NO_MESSAGES: readonly ThreadMessage[] = [];
const NAVIGATION_RECOVERY_MS = 5_000;
const WORKSPACE_DEFAULT = {ref: "@workspace-default", label: "Workspace default"};
const ignore = (): void => undefined;

/** New fleet: the first message creates the fleet and its first turn, then the page becomes that fleet's chat. */
export function NewFleetChat({workspace}: {workspace: string}) {
  const {models, loading, error, open} = useNewFleetModels(workspace);
  const [modelOverride, setModelOverride] = useState<string | null>(null);
  const defaultModel = models.find(model => model.is_default && model.eligibility.runtime);
  const creation = useFleetCreation(workspace, modelOverride);
  const [recoveryHref, setRecoveryHref] = useState<string | null>(null);
  const {destination} = creation;
  useEffect(() => {
    if (!destination) return;
    const timer = window.setTimeout(() => setRecoveryHref(destination), NAVIGATION_RECOVERY_MS);
    return () => window.clearTimeout(timer);
  }, [destination]);
  const choice = useMemo<FleetModelChoice>(() => ({
    models, selected: modelOverride ?? WORKSPACE_DEFAULT.ref,
    label: modelOverride === null ? WORKSPACE_DEFAULT.label : runtimeModelLabel(models, modelOverride),
    defaultOption: {...WORKSPACE_DEFAULT, modelRef: defaultModel?.ref,
      label: defaultModel ? `${WORKSPACE_DEFAULT.label} · ${defaultModel.label}` : WORKSPACE_DEFAULT.label},
    changing: false, loading, error, open,
    select: ref => setModelOverride(ref === WORKSPACE_DEFAULT.ref ? null : ref),
  }), [models, modelOverride, defaultModel, loading, error, open]);
  const attachments = useMemo(() => FileAttachmentAdapter.forComposer(), []);
  const adapter = useMemo(() => ({messages: NO_MESSAGES, isRunning: creation.creating, onNew: creation.onNew, adapters: {attachments}}),
    [creation.creating, creation.onNew, attachments]);
  const runtime = useExternalStoreRuntime(adapter);
  // The marker gives New fleet the fleet chat's edge-to-edge canvas (`app/globals.css`).
  return <AssistantRuntimeProvider runtime={runtime}><FleetModelContext value={choice}>
    {creation.creating ? <RouteLoading label="Starting your fleet…">
      {recoveryHref ? <Button asChild variant="outline"><a href={recoveryHref}>Open fleet conversation</a></Button> : null}
    </RouteLoading> : null}
    <div data-fleet-workspace hidden={creation.creating} className="flex min-h-0 flex-1 flex-col">
    <ChatThread label="New fleet" centered footer={<>
      {creation.error && !creation.pending.length ? <Alert variant="destructive" className="mb-md">{creation.error}</Alert> : null}
      <SteerComposer creating modelLabel={choice.label} pending={creation.pending} onResend={creation.resend} heldFilesFor={creation.heldFilesFor}
        onDismiss={creation.dismiss} onRestored={ignore} onDraft={ignore} sendError={creation.error} />
      <div className="mt-5 flex w-full flex-wrap justify-start gap-lg summary:justify-center">
        {STARTERS.map(({title, prompt}, index) => <ThreadPrimitive.Suggestion key={title} prompt={prompt} send={false} asChild>
          <Button variant="outline" size="compact" wrap disabled={creation.creating}
            className="rounded-full bg-transparent px-xl text-eyebrow font-semibold text-muted-foreground">
            {index === 0 ? <TerminalWindowIcon size={16} /> : index === 1 ? <GitPullRequestIcon size={16} /> : <UsersIcon size={16} />}{title}
          </Button>
        </ThreadPrimitive.Suggestion>)}
      </div>
    </>}><NewFleetIntro /></ChatThread>
  </div></FleetModelContext></AssistantRuntimeProvider>;
}

function NewFleetIntro() {
  return <div role="log" aria-live="off" className="mx-auto flex w-full flex-1 flex-col">
    <div className="content-entrance flex w-full flex-col items-center text-center">
      <WatchSky variant="fleet" />
      <PageTitle className="mb-lg text-new-fleet-title leading-new-fleet-title tracking-new-fleet-title">New fleet</PageTitle>
      <p className="text-new-fleet-description leading-label text-muted-foreground">What should your agents work on?</p>
    </div>
  </div>;
}
