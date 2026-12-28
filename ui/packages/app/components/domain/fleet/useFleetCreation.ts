"use client";

import type { AppendMessage } from "@assistant-ui/react";
import type { DraftRepository } from "./new-fleet-drafts";
import type { PendingSend } from "../conversation/delivery/useFleetPendingSends";
import { MessageNotSentError } from "@assistant-ui/react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useRouter } from "next/navigation";
import type { Effort } from "@/lib/api/workspace-models";
import { createFleet } from "@/lib/api/fleet-client";
import { definiteRefusal, RequestFailed, requestErrorMessage } from "@/lib/api/live-request";
import { fleetMessageText } from "@/lib/chat-message-text";
import { messageFiles, sameFiles } from "@/lib/api/message-files";
import { mintOperationId } from "@/lib/streaming/operation-id";
import { untilAborted } from "@/lib/until-aborted";
import { workspacePath } from "@/lib/workspace-routes";
import { PENDING_SEND_STATE } from "../conversation/delivery/useFleetPendingSends";

export type FleetCreation = {
  creating: boolean;
  destination: string | null;
  /** The first message that made no fleet yet, which the composer offers to send again. */
  pending: readonly PendingSend[];
  /** Why that message made no fleet, in the daemon's words where it gave them. */
  error: string | null;
  onNew: (message: AppendMessage) => Promise<void>;
  resend: (operationId: string) => void;
  /** Stops waiting for the message on its way; it comes back to the composer. */
  cancel: () => void;
  heldFilesFor: (operationId: string) => readonly File[] | undefined;
  dismiss: (operationId: string) => void;
};

type CreateOperation = {
  operationId: string;
  model: string | null;
  effort?: Effort | undefined;
  repositories: readonly DraftRepository[];
  files: readonly File[];
};
type PendingCreation = PendingSend & CreateOperation;

const NO_PENDING: readonly PendingSend[] = [];
const NO_REPOS: readonly DraftRepository[] = [];
const MINT_UNAVAILABLE = "This browser cannot name the message, so it was not sent. Try another browser.";

export type FleetCreationOptions = {
  effort?: Effort | undefined;
  effortError?: string | undefined;
  repositories?: readonly DraftRepository[];
  githubDisconnected?: boolean;
  onCreated?: (workspace: string) => void;
  onEffortRefused?: () => void;
};

/**
 * Sends a first message as `POST W/fleets`, then opens the fleet it made. A
 * refused message comes back to the composer with its reason and a Resend; a
 * message whose answer never came is sent again under the same operation, so
 * the daemon answers with the fleet it may already have made.
 */
export function useFleetCreation(
  workspace: string,
  model: string | null,
  options: FleetCreationOptions = {},
): FleetCreation {
  const repositories = options.repositories ?? NO_REPOS;
  const {effort, effortError} = options;
  const githubDisconnected = options.githubDisconnected ?? false;
  const {creating, destination, unsent, error, latest, create, cancel, remember, setError} = useCreateRequest(
    workspace,
    options,
  );

  const onNew = useCallback(async (message: AppendMessage): Promise<void> => {
    const text = fleetMessageText(message);
    const files = messageFiles(message);
    if (!text && !files.length) return;
    if (githubDisconnected && repositories.length > 0) {
      setError("Reconnect GitHub to start a fleet with these repositories.");
      throw new MessageNotSentError();
    }
    const operation = operationFor(latest.current, text, model, effort, repositories, files);
    if (operation === null) {setError(MINT_UNAVAILABLE); throw new MessageNotSentError();}
    if (effortError && operation !== latest.current) {setError(effortError); throw new MessageNotSentError();}
    if (!await create(operation, text)) throw new MessageNotSentError();
  }, [create, effort, effortError, githubDisconnected, latest, model, repositories, setError]);

  const resend = useCallback((operationId: string): void => {
    const entry = latest.current;
    if (entry?.operationId !== operationId) return;
    if (githubDisconnected && repositories.length > 0) {
      setError("Reconnect GitHub to start a fleet with these repositories.");
      return;
    }
    const replay = entry.state === PENDING_SEND_STATE.UNKNOWN;
    if (effortError && !replay) {setError(effortError); return;}
    const sendAs = replay ? entry : operationFor(null, entry.text, model, effort, repositories, entry.files);
    if (sendAs === null) {setError(MINT_UNAVAILABLE); return;}
    void create(sendAs, entry.text);
  }, [create, effort, effortError, githubDisconnected, latest, model, repositories, setError]);

  const dismiss = useCallback((operationId: string): void => {
    if (latest.current?.operationId !== operationId) return;
    remember(null);
    setError(null);
  }, [latest, remember, setError]);

  const heldFilesFor = useCallback((id: string) => unsent?.operationId === id ? unsent.files : undefined, [unsent]);
  const pending = useMemo(() => unsent ? [unsent] : NO_PENDING, [unsent]);
  return useMemo(() => ({creating, destination, pending, error, onNew, resend, cancel, heldFilesFor, dismiss}),
    [creating, destination, pending, error, onNew, resend, cancel, heldFilesFor, dismiss]);
}

/** One `POST W/fleets` at a time. It ends when the daemon answers, the
 * connection drops, the page or workspace changes, or the person cancels it;
 * a create that made no fleet stays as the unsent message. */
function useCreateRequest(workspace: string, {onCreated, onEffortRefused}: FleetCreationOptions) {
  const router = useRouter();
  const [stage, setStage] = useState<"idle" | "creating" | {destination: string}>("idle");
  const [unsent, setUnsent] = useState<PendingCreation | null>(null);
  const [error, setError] = useState<string | null>(null);
  const latest = useRef<PendingCreation | null>(null);
  const busy = useRef(false);
  const owner = useRef(new AbortController());
  const attempt = useRef<AbortController | null>(null);
  const onCreatedRef = useRef(onCreated);
  onCreatedRef.current = onCreated;
  const cancel = useCallback(() => attempt.current?.abort(), []);
  useEffect(() => {
    const controller = new AbortController();
    owner.current = controller;
    latest.current = null;
    busy.current = false;
    setUnsent(null);
    setError(null);
    setStage("idle");
    return () => {
      controller.abort();
      attempt.current?.abort();
    };
  }, [workspace]);
  const remember = useCallback((entry: PendingCreation | null) => {latest.current = entry; setUnsent(entry);}, []);
  const create = useCallback(async (operation: CreateOperation, text: string): Promise<boolean> => {
    if (busy.current) return false;
    busy.current = true;
    const {operationId, model, effort, repositories, files} = operation;
    const requestController = owner.current;
    setStage("creating"); setError(null);
    const controller = new AbortController();
    attempt.current = controller;
    const {signal} = controller;
    try {
      const created = await untilAborted(signal, () => createFleet(workspace, {
        message: text,
        operation_id: operationId,
        ...(model === null ? {} : {model_ref: model}),
        ...(effort === undefined ? {} : {reasoning_effort: effort}),
        ...(repositories.length ? {repositories: repositories.map(repo => ({
          provider: repo.provider,
          repository: repo.repository,
          ...(repo.base_branch ? {base_branch: repo.base_branch} : {}),
        }))} : {}),
        ...(files.length ? {files} : {}),
      }, signal));
      onCreatedRef.current?.(workspace);
      if (requestController.signal.aborted) return false;
      remember(null);
      // Keep creation pending until navigation replaces this composer.
      const href = workspacePath(workspace, `fleets/${encodeURIComponent(created.fleetId)}`);
      router.replace(href);
      setStage({destination: href});
      return true;
    } catch (cause) {
      if (requestController.signal.aborted) return false;
      remember({...operation, text, ...(files.length ? {hasFiles: true} : {}), submittedAtMs: Date.now(), state: outcomeOf(cause)});
      if (effort !== undefined && cause instanceof RequestFailed && cause.status === 400) onEffortRefused?.();
      setError(signal.aborted ? null : requestErrorMessage(cause));
      busy.current = false;
      setStage("idle");
      return false;
    }
  }, [workspace, router, remember, onEffortRefused]);
  const destination = typeof stage === "object" ? stage.destination : null;
  return {creating: stage !== "idle", destination, unsent, error, latest, create, cancel, remember, setError};
}

// An unconfirmed create may already exist. Replay the model, effort, repositories and
// operation the daemon saw so a switch in the picker keeps the original request recoverable.
function operationFor(
  previous: PendingCreation | null,
  text: string,
  model: string | null,
  effort: Effort | undefined,
  repositories: readonly DraftRepository[],
  files: readonly File[],
): CreateOperation | null {
  if (
    previous?.state === PENDING_SEND_STATE.UNKNOWN &&
    previous.text === text &&
    sameFiles(previous.files, files) &&
    sameRepositories(previous.repositories, repositories)
  ) {
    return previous;
  }
  try {return {operationId: mintOperationId(), model, effort, repositories, files};} catch {return null;}
}

function sameRepositories(a: readonly DraftRepository[], b: readonly DraftRepository[]): boolean {
  return (
    a.length === b.length &&
    JSON.stringify(a.map((item) => [item.provider, item.repository, item.base_branch])) ===
      JSON.stringify(b.map((item) => [item.provider, item.repository, item.base_branch]))
  );
}

function outcomeOf(cause: unknown): PendingSend["state"] {
  if (cause instanceof RequestFailed && cause.status === 401) return PENDING_SEND_STATE.SESSION;
  return definiteRefusal(cause) ? PENDING_SEND_STATE.REFUSED : PENDING_SEND_STATE.UNKNOWN;
}
