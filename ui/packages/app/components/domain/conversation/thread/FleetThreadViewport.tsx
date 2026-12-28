"use client";

import { memo, useRef } from "react";
import { ThreadPrimitive, useAuiState } from "@assistant-ui/react";
import { ArchiveIcon } from "@phosphor-icons/react/ssr";
import { Button } from "@agentsfleet/design-system";
import { CONNECTION_STATUS, type ConnectionStatus, type UseFleetTurnStreamResult } from "../stream/useFleetTurnStream";
import { SteerComposer, type SteerComposerProps } from "../composer/SteerComposer";
import { FleetConnectionIndicator } from "../chrome/FleetConnectionIndicator";
import { FleetLiveUpdates } from "../chrome/FleetLiveUpdates";
import { FleetConnectionNotice } from "../chrome/FleetConnectionNotice";
import { renderFleetMessage } from "../../activity/messages/fleetMessageRenderers";
import { SettledReplyStatus } from "../../activity/replies/FleetReplyAnnouncements";
import { ChatThread } from "../../shared/chat/ChatThread";
import { WakeupStrip } from "../../schedules/WakeupStrip";
import { ChangesStrip } from "../summary/ChangesStrip";
import { FleetConversationApproval } from "./FleetConversationApproval";
import { FleetQuestionPresentation } from "../../approvals/FleetQuestionPresentation";
import type { BindFleetQuestion } from "../../approvals/FleetQuestion";
import type { AddressedSendReceipt } from "../delivery/useFleetMessageDelivery";

const PANEL_TITLE = "Chat";
const EMPTY_HINT = "Message this fleet or wait for its next trigger. Activity and outcomes appear here.";

type FleetThreadViewportProps = Omit<SteerComposerProps, "inputRef"> & {
  archived?: boolean;
  schedulesInSummary?: boolean;
  turnsCount: number;
  connectionStatus: ConnectionStatus;
  /** Reconnects the live stream from the composer flap. */
  onRetry: () => void;
  bindQuestion?: BindFleetQuestion;
  historyFailed?: boolean;
  historyRecovery?: UseFleetTurnStreamResult["historyRecovery"];
  forwarded?: AddressedSendReceipt;
  onOpenAddressedChat?: (fleetId: string) => void;
};

// Memoised: the thread re-renders on every streamed flush, and nothing this
// shell draws moves with one. The messages below subscribe on their own.
export const FleetThreadViewport = memo(function FleetThreadViewport({
  schedulesInSummary, turnsCount, connectionStatus, onRetry, pending, onResend, heldFilesFor, onDismiss, onRestored, onDraft, turnStop, modelLabel, archived = false, bindQuestion, answeringQuestion, historyFailed, historyRecovery, forwarded, onOpenAddressedChat,
}: FleetThreadViewportProps) {
  const draft = useRef<HTMLTextAreaElement>(null);
  const paused = connectionStatus === CONNECTION_STATUS.OFFLINE || connectionStatus === CONNECTION_STATUS.RECONNECTING
    || historyRecovery === "failed" || historyRecovery === "retrying";
  return <FleetLiveUpdates paused={paused}>
    <FleetQuestionPresentation>
      <ChatThread testId="fleet-thread-root" archived={archived} label="Fleet chat" question={answeringQuestion} footer={<>
        {archived ? null : <><ChangesStrip />{!schedulesInSummary && <WakeupStrip />}</>}
        <FleetConnectionNotice status={connectionStatus} historyRecovery={historyRecovery} onRetry={onRetry} focusTarget={draft} />
        {forwarded && onOpenAddressedChat && <div key={forwarded.turnId} className="mb-sm flex flex-wrap items-center gap-sm text-label text-muted-foreground">
          <output className="wrap-anywhere">
            <span>Sent to @{forwarded.fleetName}</span>{" "}
            <span className="text-text-subtle">Replies will wake this fleet.</span>
          </output>
          <Button type="button" variant="ghost" size="compact" className="min-h-11 summary:min-h-9" onClick={() => onOpenAddressedChat(forwarded.fleetId)}>Open chat</Button>
        </div>}
        {archived ? <p className="flex items-center justify-start gap-md border-t border-border p-xl text-label text-muted-foreground summary:justify-center [&>svg]:shrink-0"><ArchiveIcon size={16} aria-hidden="true" />Archived · Permanently stopped. History is read-only.</p>
          : <SteerComposer inputRef={draft} modelLabel={modelLabel} pending={pending} onResend={onResend} heldFilesFor={heldFilesFor} onDismiss={onDismiss} onRestored={onRestored} onDraft={onDraft} turnStop={turnStop} answeringQuestion={answeringQuestion} />}
      </>}>
        <SettledReplyStatus><ChatHistory archived={archived} turnsCount={turnsCount} connectionStatus={connectionStatus} bindQuestion={bindQuestion} historyFailed={historyFailed} /></SettledReplyStatus>
      </ChatThread>
    </FleetQuestionPresentation>
  </FleetLiveUpdates>;
});

function ChatHistory({ archived, turnsCount, connectionStatus, bindQuestion, historyFailed }: Pick<FleetThreadViewportProps, "archived" | "turnsCount" | "connectionStatus" | "bindQuestion" | "historyFailed">) {
  const readingHistory = useAuiState(s => s.thread.isLoadingEarlier);
  const hasEarlier = useAuiState(s => s.thread.hasEarlier);
  // Only an empty live conversation waits on the stream or invites a message.
  const isIdleEmpty = !archived && turnsCount === 0 && connectionStatus === CONNECTION_STATUS.LIVE;
  return (
    // A log is a polite live region by default, and a streamed reply rewrites
    // it on every flush — a screen reader re-read the growing answer each
    // time. The log stays quiet; a settled reply is announced once, by the
    // status beside it.
    <div
      role="log"
      aria-live="off"
      aria-label={PANEL_TITLE}
      // `flex-1`, not `min-h-full`: the log takes only the height left beside
      // the footer, so a short thread does not scroll and the sticky composer
      // never covers its newest rows. Top-aligned, as the viewport's top
      // anchor expects: a bottom-aligned short thread slid down by the height
      // of every Thought that folded above the composer.
      className="mx-auto flex w-full max-w-chat flex-1 flex-col justify-start py-md"
    >
      {hasEarlier && <ThreadPrimitive.LoadEarlier asChild>
        <Button variant="ghost" size="sm" className="self-center" aria-disabled={readingHistory || undefined}>
          <span aria-live="polite" data-chat-loading={readingHistory}>
            {readingHistory ? "Loading history…" : historyFailed ? "Retry loading history" : "Load earlier messages"}
          </span>
        </Button>
      </ThreadPrimitive.LoadEarlier>}
      {!archived && !turnsCount && !readingHistory && !historyFailed && <FleetConnectionIndicator status={connectionStatus} />}
      {isIdleEmpty ? (
        <p className="px-sm py-lg text-sm text-muted-foreground">{EMPTY_HINT}</p>
      ) : null}
      <ThreadPrimitive.Messages>{renderFleetMessage}</ThreadPrimitive.Messages>
      <FleetConversationApproval bindQuestion={bindQuestion} />
    </div>
  );
}
