"use client";

import { useSyncExternalStore, type RefObject } from "react";
import { Button } from "@agentsfleet/design-system";
import { noSendsOut, sendsOut } from "@/lib/streaming/sends-out";
import { useSlowRequest } from "../../shared/chat/use-slow-request";
import { PENDING_SEND_STATE, type PendingSend } from "../delivery/useFleetPendingSends";

type Props = {
  entries: readonly PendingSend[];
  heldFilesFor?: (operationId: string) => readonly File[] | undefined;
  draftRef: RefObject<HTMLTextAreaElement | null>;
};

/**
 * The sends of this page still on their way. Nothing here ends one by the
 * clock, so each slow one says so and can be cancelled; its text then comes
 * back with the other unsent messages. A send another tab has out is that
 * tab's to cancel, so it is not listed.
 */
export function SendingNotices({entries, heldFilesFor, draftRef}: Props) {
  const out = useSyncExternalStore(sendsOut.subscribe, sendsOut.ids, noSendsOut);
  return entries.filter(entry => entry.state === PENDING_SEND_STATE.SENDING && out.has(entry.operationId))
    .map(entry => <SendingNotice key={entry.operationId} draftRef={draftRef} operationId={entry.operationId}
      message={[entry.text, ...(heldFilesFor?.(entry.operationId) ?? []).map(file => file.name)].filter(Boolean).join(", ")} />);
}

function SendingNotice({operationId, message, draftRef}: {operationId: string; message: string; draftRef: Props["draftRef"]}) {
  const slow = useSlowRequest(true);
  if (!slow) return null;
  const cancel = () => {
    sendsOut.cancel(operationId);
    draftRef.current?.focus();
  };
  return <div className="flex min-w-0 items-center gap-md text-label text-muted-foreground">
    <output className="min-w-0 flex-1 truncate" title={message}>Still sending <span className="text-foreground">{message}</span></output>
    <Button type="button" variant="link" size="sm" className="min-h-8 shrink-0 px-sm text-primary pointer-coarse:min-h-11"
      aria-label={`Cancel sending ${message}`} onClick={cancel}>Cancel</Button>
  </div>;
}
