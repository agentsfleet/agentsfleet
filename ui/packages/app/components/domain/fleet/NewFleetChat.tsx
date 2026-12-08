"use client";

import type { ThreadMessage } from "@assistant-ui/react";
import { useEffect, useMemo, useState } from "react";
import { AssistantRuntimeProvider, ThreadPrimitive, useExternalStoreRuntime } from "@assistant-ui/react";
import { GitPullRequestIcon, TerminalWindowIcon, UsersIcon } from "@phosphor-icons/react/ssr";
import { Alert, BrandMark, Button, PageTitle } from "@agentsfleet/design-system";
import starters from "@/public/fleet-starters.json" with { type: "json" };
import { runtimeModelLabel } from "@/lib/api/workspace-models";
import { RouteLoading } from "@/components/layout/RouteLoading";
import { ChatThread } from "../shared/chat/ChatThread";
import { SteerComposer } from "../conversation/composer/SteerComposer";
import { FleetModelContext, type FleetModelChoice } from "../models/FleetModelContext";
import { useNewFleetModels } from "./use-new-fleet-models";
import { useFleetCreation } from "./useFleetCreation";
import { PreviewAttachmentAdapter } from "@/lib/api/preview-attachment-adapter";

const STARTERS: readonly {title: string; prompt: string}[] = starters;
const NO_MESSAGES: readonly ThreadMessage[] = [];
const NAVIGATION_RECOVERY_MS = 5_000;
const ignore = (): void => undefined;

/** New fleet: the first message creates the fleet and its first turn, then the page becomes that fleet's chat. */
export function NewFleetChat({workspace}: {workspace: string}) {
  const {models, loading, error, open} = useNewFleetModels(workspace);
  const [modelOverride, setModelOverride] = useState<string | null>(null);
  const creation = useFleetCreation(workspace, modelOverride);
  const [recoveryHref, setRecoveryHref] = useState<string | null>(null);
  const {destination} = creation;
  useEffect(() => {
    if (!destination) return;
    const timer = window.setTimeout(() => setRecoveryHref(destination), NAVIGATION_RECOVERY_MS);
    return () => window.clearTimeout(timer);
  }, [destination]);
  const choice = useMemo<FleetModelChoice>(() => ({
    models, selected: modelOverride, label: modelOverride === null ? "Choose model" : runtimeModelLabel(models, modelOverride),
    changing: false, loading, error, open, select: setModelOverride,
  }), [models, modelOverride, loading, error, open]);
  const attachments = useMemo(() => new PreviewAttachmentAdapter(workspace, null, null), [workspace]);
  useEffect(() => {attachments.connect(); return () => attachments.dispose();}, [attachments]);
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
      <SteerComposer creating modelLabel={choice.label} pending={creation.pending} onResend={creation.resend}
        onDismiss={creation.dismiss} onRestored={ignore} onDraft={ignore} sendError={creation.error} />
      <div className="mt-5 flex w-full flex-wrap justify-start gap-lg summary:justify-center">
        {STARTERS.map(({title, prompt}, index) => <ThreadPrimitive.Suggestion key={title} prompt={prompt} send={false} asChild>
          <Button variant="outline" size="compact" wrap disabled={creation.creating}
            className="rounded-full bg-transparent px-xl text-eyebrow font-semibold text-muted-foreground">
            {index === 0 ? <TerminalWindowIcon size={16} /> : index === 1 ? <GitPullRequestIcon size={16} /> : <UsersIcon size={16} />}{title}
          </Button>
        </ThreadPrimitive.Suggestion>)}
      </div>
    </>}>
      <div role="log" aria-live="off" className="mx-auto flex w-full max-w-chat flex-1 flex-col">
        <div className="content-entrance flex w-full flex-col items-center text-center">
          <BrandMark viewBox="-4 -4 32 32" className="mb-2xl size-11 rounded-brand bg-brand-tile text-brand-ray" aria-hidden="true" />
          <PageTitle className="mb-lg text-new-fleet-title leading-new-fleet-title tracking-new-fleet-title">New fleet</PageTitle>
          <p className="text-new-fleet-description leading-label text-muted-foreground">Send a message to start your fleet.</p>
        </div>
      </div>
    </ChatThread>
  </div></FleetModelContext></AssistantRuntimeProvider>;
}
