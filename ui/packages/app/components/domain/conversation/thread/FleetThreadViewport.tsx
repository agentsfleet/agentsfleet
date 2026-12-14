"use client";

import { memo, useRef } from "react";
import { ThreadPrimitive, useAuiState } from "@assistant-ui/react";
import { ArchiveIcon } from "@phosphor-icons/react/ssr";
import { Button, Skeleton } from "@agentsfleet/design-system";
import { CONNECTION_STATUS, type ConnectionStatus } from "../stream/useFleetTurnStream";
import { SteerComposer, type SteerComposerProps } from "../composer/SteerComposer";
import { FleetConnectionNotice } from "../chrome/FleetConnectionNotice";
import { renderFleetMessage } from "../../activity/messages/fleetMessageRenderers";
import { SettledReplyStatus } from "../../activity/replies/FleetReplyAnnouncements";
import { ChatThread } from "../../shared/chat/ChatThread";
import { WakeupStrip } from "../../schedules/WakeupStrip";
import { ChangesStrip } from "../summary/ChangesStrip";
import { FleetConversationApproval } from "./FleetConversationApproval";
import { FleetQuestionPresentation } from "../../approvals/FleetQuestionPresentation";
import type { BindFleetQuestion } from "../../approvals/FleetQuestion";

const PANEL_TITLE = "Chat";
const EMPTY_HINT = "Message this fleet or wait for its next trigger. Activity and outcomes appear here.";
const BACKFILL_LABEL = "Loading recent activity";

type FleetThreadViewportProps = Omit<SteerComposerProps, "inputRef"> & {
  archived?: boolean;
  turnsCount: number;
  connectionStatus: ConnectionStatus;
  /** Reconnects the live stream from the composer flap. */
  onRetry: () => void;
  bindQuestion?: BindFleetQuestion;
  historyFailed?: boolean;
};

// Memoised: the thread re-renders on every streamed flush, and nothing this
// shell draws moves with one. The messages below subscribe on their own.
export const FleetThreadViewport = memo(function FleetThreadViewport({
  turnsCount, connectionStatus, onRetry, pending, onResend, canResendImage, onDismiss, onRestored, onDraft, turnStop, modelLabel, archived = false, bindQuestion, answeringQuestion, historyFailed,
}: FleetThreadViewportProps) {
  const draft = useRef<HTMLTextAreaElement>(null);
  return <ChatThread testId="fleet-thread-root" archived={archived} label="Fleet chat" question={answeringQuestion} footer={<>
    {archived ? null : <><ChangesStrip /><WakeupStrip /></>}
    <FleetConnectionNotice status={connectionStatus} onRetry={onRetry} focusTarget={draft} />
    {archived ? <p className="flex items-center justify-start gap-md border-t border-border p-xl text-label text-muted-foreground summary:justify-center [&>svg]:shrink-0"><ArchiveIcon size={16} aria-hidden="true" />Archived · Permanently stopped. History is read-only.</p>
      : <SteerComposer inputRef={draft} modelLabel={modelLabel} pending={pending} onResend={onResend} canResendImage={canResendImage} onDismiss={onDismiss} onRestored={onRestored} onDraft={onDraft} turnStop={turnStop} answeringQuestion={answeringQuestion} />}
  </>}>
    <SettledReplyStatus><ChatHistory turnsCount={turnsCount} connectionStatus={connectionStatus} bindQuestion={bindQuestion} historyFailed={historyFailed} /></SettledReplyStatus>
  </ChatThread>;
});

function BackfillSkeleton() {
  return (
    <div
      className="flex w-full flex-col gap-md py-lg"
      data-testid="backfill-skeleton"
    >
      <output className="sr-only">{BACKFILL_LABEL}</output>
      <Skeleton className="h-12 w-full rounded-md" />
      <Skeleton className="h-12 w-3/4 rounded-md" />
      <Skeleton className="h-12 w-2/3 rounded-md" />
    </div>
  );
}

function ChatHistory({ turnsCount, connectionStatus, bindQuestion, historyFailed }: Pick<FleetThreadViewportProps, "turnsCount" | "connectionStatus" | "bindQuestion" | "historyFailed">) {
  const readingHistory = useAuiState(s => s.thread.isLoadingEarlier);
  const isAwaitingFirstFrames =
    turnsCount === 0 &&
    (connectionStatus === CONNECTION_STATUS.CONNECTING ||
      connectionStatus === CONNECTION_STATUS.RECONNECTING);
  const isIdleEmpty = turnsCount === 0 && connectionStatus === CONNECTION_STATUS.LIVE;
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
      {readingHistory ? <output data-chat-loading="true" className="py-xs text-center text-label text-muted-foreground">Loading history…</output>
        : historyFailed ? <ThreadPrimitive.LoadEarlier asChild>
          <Button variant="ghost" size="sm" className="self-center">Retry loading history</Button>
        </ThreadPrimitive.LoadEarlier> : null}
      {isAwaitingFirstFrames ? <BackfillSkeleton /> : null}
      {isIdleEmpty ? (
        <p className="px-sm py-lg text-sm text-muted-foreground">{EMPTY_HINT}</p>
      ) : null}
      <FleetQuestionPresentation>
        <ThreadPrimitive.Messages>{renderFleetMessage}</ThreadPrimitive.Messages>
        <FleetConversationApproval bindQuestion={bindQuestion} />
      </FleetQuestionPresentation>
    </div>
  );
}
