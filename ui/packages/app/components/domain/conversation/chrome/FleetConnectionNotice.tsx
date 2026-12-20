"use client";

import { useEffect, useId, useRef, useState, type RefObject } from "react";
import { Alert, Button } from "@agentsfleet/design-system";
import { WarningCircleIcon } from "@phosphor-icons/react/ssr";

import { CONNECTION_STATUS, type ConnectionStatus, type UseFleetTurnStreamResult } from "../stream/useFleetTurnStream";

const OFFLINE_MESSAGE = "Live updates paused";
/** What a person removed from the account reads where the stream's state shows. */
export const ACCESS_REVOKED_MESSAGE = "You no longer have access to this workspace.";
const NOTICE_TEST_ID = "fleet-connection-notice";

type NoticeProps = {
  status: ConnectionStatus;
  historyRecovery?: UseFleetTurnStreamResult["historyRecovery"];
  onRetry: () => void;
  focusTarget?: RefObject<HTMLElement | null>;
};

function useConnectionFeedback({status, historyRecovery, focusTarget}: NoticeProps) {
  const retryFocusedRef = useRef(false);
  const interrupted = useRef<"history" | "connection" | null>(null);
  const [announcement, setAnnouncement] = useState("");
  const history = status === CONNECTION_STATUS.LIVE ? historyRecovery : null;
  const canRetry = status === CONNECTION_STATUS.OFFLINE || history === "failed";
  const reconnecting = status === CONNECTION_STATUS.RECONNECTING || history === "retrying";
  const message = history ? "Some messages may be missing" : OFFLINE_MESSAGE;
  const button = history ? (reconnecting ? "Retrying…" : "Retry history") : (reconnecting ? "Reconnecting…" : "Reconnect");
  useEffect(() => {
    if (canRetry || reconnecting) {
      interrupted.current = history ? "history" : "connection";
      setAnnouncement(reconnecting ? (history ? "Recovering history." : "Reconnecting live updates.") : message);
      return;
    }
    const restored = interrupted.current && status === CONNECTION_STATUS.LIVE;
    setAnnouncement(restored ? (interrupted.current === "history" ? "History restored." : "Live updates restored.") : "");
    const target = focusTarget?.current;
    if (restored && retryFocusedRef.current && target && target.ownerDocument.activeElement === target.ownerDocument.body) {
      target.focus({preventScroll: true});
    }
    interrupted.current = null;
    retryFocusedRef.current = false;
  }, [canRetry, reconnecting, status, focusTarget, history, message]);

  return {retryFocusedRef, announcement, canRetry, reconnecting, message, button};
}

export function FleetConnectionNotice(props: NoticeProps) {
  const {status, onRetry} = props;
  const description = useId();
  const {retryFocusedRef, announcement, canRetry, reconnecting, message, button} = useConnectionFeedback(props);
  if (status === CONNECTION_STATUS.REVOKED) {
    return (
      <Alert variant="destructive" data-testid={NOTICE_TEST_ID} className="mb-sm flex w-full items-center gap-md rounded-md px-lg py-sm">
        {ACCESS_REVOKED_MESSAGE}
      </Alert>
    );
  }
  return <>
    <output className="sr-only">{announcement}</output>
    {canRetry || reconnecting ? <div className="flex justify-center pb-md">
      <div data-testid={NOTICE_TEST_ID} className="flex w-fit max-w-full items-center gap-sm rounded-md border border-border bg-muted pr-xs pl-lg text-eyebrow leading-eyebrow text-muted-foreground">
        <span className="flex min-w-0 items-center gap-sm">
          <WarningCircleIcon size={16} className="shrink-0 text-warning" aria-hidden="true" />
          <span id={description} className="text-warning">{message}</span>
        </span>
        <Button data-connection-action="" size="compact" variant="ghost" className="shrink-0 text-pulse hover:bg-accent aria-disabled:cursor-default aria-disabled:text-muted-foreground"
          aria-describedby={description} aria-disabled={reconnecting || undefined} onClick={() => {if (canRetry) onRetry();}}
          onFocus={() => {retryFocusedRef.current = true;}} onBlur={() => {retryFocusedRef.current = false;}}>
          <span data-chat-loading={reconnecting}>{button}</span>
        </Button>
      </div>
    </div> : null}
  </>;
}
