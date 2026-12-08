"use client";

import { RETRIED_REQUEST } from "@/lib/chat-message-text";
import type { FleetSources } from "@/lib/fleet-sources";
import type { Schedule } from "@/lib/api/schedule-types";

import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  AssistantRuntimeProvider,
  useExternalStoreRuntime,
  type AppendMessage,
  type AssistantRuntime,
} from "@assistant-ui/react";
import {
  DashboardPanel,
} from "@agentsfleet/design-system";
import {
  CONNECTION_STATUS,
  useFleetTurnStream,
} from "../stream/useFleetTurnStream";
import { useFleetThreadEntries } from "./useFleetThreadEntries";
import { mergePreviewEntries, useFleetUploadPreviews, type FleetConversationEntry } from "../composer/useFleetUploadPreviews";
import type { TurnRow } from "@/lib/api/turns";
import { SenderLabelProvider } from "../../activity/messages/FleetMessageRow";
import { SenderNamesProvider } from "../../shared/identity/SenderNames";
import { senderNamesFrom, type SenderName } from "@/lib/turns/sender-names";
import { FleetConnectionIndicator, useArrivalCue } from "../chrome/FleetConnectionIndicator";
import { useFleetPendingSends } from "../delivery/useFleetPendingSends";
import { useCurrentUser } from "@/lib/auth/client";
import { ACTOR } from "@/lib/turns/turn-summary";
import { useMessageDelivery, useOpenFleet } from "../delivery/useFleetMessageDelivery";
import { useFleetSteerQueue } from "../delivery/useFleetSteerQueue";
import { useTurnStop } from "../composer/useTurnStop";
import { reportsOwnRun } from "../../activity/replies/fleetReplyMessage";
import { FleetConversationLayout } from "../../shared/summary/FleetWorkSidebar";
import { FleetThreadViewport } from "./FleetThreadViewport";
import { FleetScopeProvider } from "../stream/FleetScope";
import { FleetDurableTaskProvider } from "../../tasks/FleetTaskProvider";
import { DurableTaskPanel } from "../../tasks/TaskPanel";
import { FLEET_CHAT_CONFIG } from "../../activity/tools/FleetToolRegistry";
import { useReloadListsAfter } from "../../fleet/FleetListsProvider";
import { TERMINAL_STATUSES } from "@/lib/streaming/fleet-stream-row";
import type { BindFleetQuestion } from "../../approvals/FleetQuestion";
import { useFleetHistory } from "./useFleetHistory";

export type FleetThreadProps = {
  archived?: boolean;
  schedules?: readonly Schedule[];
  approvals?: {count: number; href: string};
  sources?: FleetSources;
  modelLabel?: string;
  /** What sits beside the chat under its current work: the fleet's lists and switches. */
  lists?: ReactNode;
  workspaceId: string;
  fleetId: string;
  /** The console's own fleet — the name a fleet reply is labelled with. */
  senderLabel: string;
  /**
   * Server-rendered initial turn rows. The browser holds no credential —
   * this data is fetched in the parent Server Component and passed as a
   * prop; live updates arrive over the cookie-authed SSE route handler.
   */
  initial: TurnRow[];
  historyCursor?: string | null;
  /**
   * The signed-in user as the server rendered the page. The pending-send
   * ledger is keyed by user, and the client learns the user only once its
   * auth script loads: a send made before then went to a ledger that vanished
   * when it did, taking its Resend with it.
   */
  viewer: string | null;
  /** The fleet's account members a thread can name, by the actor each one's
   * messages record; the server read them beside the thread. */
  senderNames: readonly SenderName[];
};

/**
 * Operator-facing chat surface backed by the durable turn log. Wraps
 * `@assistant-ui/react` over `useFleetTurnStream` + `postSteer` (the same-origin
 * `/live` steer route); `fleetMessageRenderers` paints each durable turn as the
 * approved conversation row.
 *
 * The runtime is told the thread runs while the newest turn is one this tab
 * sent and its reply is still running, and every send goes through a queue (`useFleetSteerQueue`), so a run
 * never closes the composer: assistant-ui routes a send made mid-run to the
 * queue's steer lane instead of refusing it. That flag is what the viewport's
 * top anchor keys on to hold the viewer's place while their reply grows and
 * folds; any other sender's reply, another tab's included, leaves it off
 * (`reportsOwnRun`).
 */
export function FleetThread(props: FleetThreadProps) {
  const identity = useCurrentUser();
  const subject = identity.isLoaded ? identity.userId : identity.userId ?? props.viewer;
  return <OwnedFleetThread key={JSON.stringify([props.workspaceId, props.fleetId, subject])} {...props} />;
}

function OwnedFleetThread(props: FleetThreadProps) {
  const {stream, arrived, names, ledger, delivery, runtime, subject, previewCount, files, bindQuestion, answeringQuestion, historyFailed} = useThreadRuntime(props);
  const turnStop = useTurnStop(props.workspaceId, props.fleetId, stream.turns, stream.reconcileRows);
  const settledTurns = useMemo(() => stream.turns.filter(turn => TERMINAL_STATUSES.has(turn.status)).length, [stream.turns]);
  useReloadListsAfter(settledTurns);
  const {connectionStatus} = stream;
  const showHeaderCue = connectionStatus === CONNECTION_STATUS.CONNECTING || (connectionStatus === CONNECTION_STATUS.LIVE && arrived);
  const durableTaskSubject = stream.connectionStatus === CONNECTION_STATUS.REVOKED ? null : subject;
  const {workTurns} = stream;
  const work = useMemo(() => <DurableTaskPanel approvalsInChat workspaceId={props.workspaceId} fleetId={props.fleetId}
    subject={durableTaskSubject} revision={stream.durableTasksSeq} turns={workTurns} sources={props.sources} readOnly={props.archived} />, [props.sources, props.workspaceId, props.fleetId, durableTaskSubject, stream.durableTasksSeq, workTurns, props.archived]);
  return (
    <AssistantRuntimeProvider runtime={runtime} config={FLEET_CHAT_CONFIG}>
      <FleetScopeProvider workspaceId={props.workspaceId} fleetId={props.fleetId}>
        <SenderLabelProvider senderLabel={props.senderLabel}>
          <SenderNamesProvider names={names}>
            <DashboardPanel id="fleet-chat-transcript" padding="none"
              className="relative flex min-h-0 flex-1 flex-col overflow-clip rounded-none border-0 bg-background">
              {showHeaderCue ? <div data-testid="fleet-chat-header"
                className="pointer-events-none absolute right-lg top-sm z-20 rounded-md border border-border bg-background px-sm py-xs shadow-sm">
                <FleetConnectionIndicator status={stream.connectionStatus} arrived={arrived} />
              </div> : null}
              <FleetDurableTaskProvider files={files} workspaceId={props.workspaceId} fleetId={props.fleetId} subject={durableTaskSubject} revision={stream.durableTasksSeq} turns={workTurns} sources={props.sources} schedules={props.schedules} approvals={props.approvals} approvalRevision={stream.approvalsSeq} readOnly={props.archived}>
              <FleetConversationLayout work={durableTaskSubject && props.lists ? <>{work}{props.lists}</> : work}><FleetThreadViewport modelLabel={props.modelLabel}
                archived={props.archived} bindQuestion={bindQuestion} answeringQuestion={answeringQuestion} historyFailed={historyFailed}
                turnsCount={stream.turns.length + previewCount} connectionStatus={connectionStatus}
                onRetry={stream.retryConnection} pending={ledger.pending} onResend={delivery.resend}
                canResendImage={delivery.canResendImage} onDismiss={delivery.dismiss} onRestored={delivery.noteRestored} onDraft={delivery.noteDraft} turnStop={turnStop} /></FleetConversationLayout>
              </FleetDurableTaskProvider>
            </DashboardPanel>
          </SenderNamesProvider>
        </SenderLabelProvider>
      </FleetScopeProvider>
    </AssistantRuntimeProvider>
  );
}

function useThreadRuntime({workspaceId, fleetId, senderLabel, initial, historyCursor, viewer, senderNames, archived = false}: FleetThreadProps) {
  const stream = useFleetTurnStream(workspaceId, fleetId, initial);
  // Connection chrome disappears after its arrival cue settles.
  const arrived = useArrivalCue(stream.connectionStatus);
  // The signed-in identity scopes the durable pending-send ledger.
  const identity = useCurrentUser();
  const subject = identity.isLoaded ? identity.userId : identity.userId ?? viewer;
  const history = useFleetHistory(workspaceId, fleetId, historyCursor, stream.reconcileRows,
    subject !== null && stream.connectionStatus !== CONNECTION_STATUS.REVOKED);
  const names = useMemo(() => senderNamesFrom(subject, senderNames), [subject, senderNames]);
  const ledger = useFleetPendingSends({ subject, workspaceId, fleetId });
  const openFleet = useOpenFleet(workspaceId, fleetId);
  // Stable registry methods keep delivery independent of streamed frames.
  const delivery = useMessageDelivery({
    workspaceId,
    fleetId,
    fleetName: senderLabel, openFleet,
    sentAs: subject === null ? undefined : `${ACTOR.STEER_PREFIX}${subject}`,
    appendOptimistic: stream.appendOptimistic,
    reconcileOptimistic: stream.reconcileOptimistic,
    discardOptimistic: stream.discardOptimistic,
    writers: ledger.writers,
  });
  // The runtime built below: its composer takes a refused draft back, and an upload reads what it sends.
  const runtimeRef = useRef<AssistantRuntime | null>(null);
  const previews = useFleetUploadPreviews({workspaceId, fleetId, subject, turns: stream.turns, onNew: delivery.onNew, runtime: runtimeRef});
  const question = useRef<Parameters<BindFleetQuestion>[0]>(null);
  const [answeringQuestion, setAnsweringQuestion] = useState(false);
  const bindQuestion: BindFleetQuestion = useCallback(answer => {
    question.current = answer;
    setAnsweringQuestion(answer !== null);
  }, []);
  const deliver = previews.onNew;
  const onNew = useCallback((message: AppendMessage) => {
    if (question.current && !message.metadata.custom[RETRIED_REQUEST]) return question.current(message);
    return deliver(message);
  }, [deliver]);
  const { entries, convertEntry } = useFleetThreadEntries(stream.turns, stream.convertTurn, previews.groupBreaks);
  const messages = useMemo(() => mergePreviewEntries(entries, previews.entries), [entries, previews.entries]);
  const convertMessage = useCallback((entry: FleetConversationEntry) => entry.kind === "upload-preview" ? entry.message : convertEntry(entry), [convertEntry]);
  const adapters = useMemo(() => ({attachments: previews.attachments}), [previews.attachments]);
  // Queueing permits another send while this viewer's newest reply runs.
  const queue = useFleetSteerQueue(onNew, runtimeRef);
  const isRunning = useMemo(() => reportsOwnRun(stream.turns, subject), [stream.turns, subject]);
  const adapter = useMemo(
    () => ({ isDisabled: archived, isRunning, messages, convertMessage, onNew, queue, adapters,
      hasEarlier: history.hasEarlier, onLoadEarlier: history.load }),
    [archived, isRunning, messages, convertMessage, onNew, queue, adapters, history.hasEarlier, history.load],
  );
  const runtime = useExternalStoreRuntime<FleetConversationEntry>(adapter);
  useEffect(() => {
    runtimeRef.current = runtime;
    return () => { runtimeRef.current = null; };
  }, [runtime]);
  return {stream, arrived, names, ledger, delivery, runtime, subject, previewCount: previews.entries.length, files: previews.files, bindQuestion, answeringQuestion, historyFailed: history.failed};
}
