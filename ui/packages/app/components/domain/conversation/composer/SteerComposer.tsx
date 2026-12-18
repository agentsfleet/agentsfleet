"use client";

import { OverflowLabel } from "@/components/shared/OverflowLabel";
import type { TurnStop } from "./useTurnStop";
import { FleetAddressInput } from "./FleetAddressInput";
import { useEffect, useId, useMemo, useRef, type RefObject } from "react";
import Link from "next/link";
import { usePathname } from "next/navigation";
import { ComposerPrimitive, ThreadPrimitive, useAui, useAuiState } from "@assistant-ui/react";
import { Alert, Button, List, ListItem, cn } from "@agentsfleet/design-system";
import { ArrowUpIcon, ClockClockwiseIcon, WarningCircleIcon } from "@phosphor-icons/react/ssr";
import { PENDING_SEND_STATE, type PendingSend } from "../delivery/useFleetPendingSends";
import { signInPath } from "@/lib/auth/sign-in-redirect";
import { fleetComposerText } from "@/lib/chat-message-text";
import { parseChatAddress } from "@/lib/chat-address";
import { ChatComposerFrame, ChatComposerHint } from "../../shared/chat/ChatComposerFrame";
import { ChatStopButton } from "@/components/domain/shared/chat/ChatStopButton";
import { useFleetModelChoice } from "../../models/FleetModelContext";
import { FleetMentionButton } from "./FleetMentionButton";
import { FleetModelSelect } from "../../models/FleetModelSelect";
import { AddFiles, ComposerUploadAttachments } from "./UploadAttachments";

const PLACEHOLDER = "Message your fleet…";
const NEW_FLEET_PLACEHOLDER = "What would you like your fleet to do?";
const SEND_LABEL = "Send";
const STOP_LABEL = "Stop";
const COMPOSER_LABEL = "Chat composer";
const NEW_FLEET_LABEL = "New fleet composer";
const SESSION_EXPIRED = "Your session expired. Sign in again before sending this message.";
const SEND_FAILED = "Message not sent.";
const SEND_UNCONFIRMED = "Sending was interrupted.";
const SEND_CONFLICT = "This message conflicts with one already sent.";
const SIGN_IN_LABEL = "Sign in";
const RETRY_LABEL = "Try again";
const SEND_AS_NEW_LABEL = "Send as new";
const NOTICES_LABEL = "Unsent messages";
// In flight, or dismissed: neither is the operator's to act on here.
const NOT_NOTICED: ReadonlySet<PendingSend["state"]> = new Set([PENDING_SEND_STATE.SENDING, PENDING_SEND_STATE.DISMISSED]);

// The composer is a persistent part of the transcript: a compact, bordered
// field that grows with the message while leaving the visible conversation in
// place. It never disables itself on the live feed's state — sending is an
// authenticated write that does not touch the stream.
export type SteerComposerProps = {
  inputRef?: RefObject<HTMLTextAreaElement | null>;
  modelLabel?: string;
  /** The fleet's ledger of unresolved sends; the notice lists every one not in flight. */
  pending: readonly PendingSend[];
  onResend: (operationId: string) => void;
  canResendFiles?: (operationId: string, draft?: readonly File[]) => boolean;
  onDismiss: (operationId: string) => void;
  /** The composer put this send's text back on mount, so a Send of it unchanged is that send again. */
  onRestored: (operationId: string, text: string) => void;
  /** Every draft the composer holds, so a failed send's id follows only its own returned text. */
  onDraft: (text: string) => void;
  /** Stop for the turn this fleet is working on; absent where no turn can be stopped. */
  turnStop?: TurnStop;
  /** The message creates the fleet: there is no fleet yet to upload to or address from. */
  creating?: boolean;
  sendError?: string | null;
  answeringQuestion?: boolean;
};

export function SteerComposer({ pending, onResend, canResendFiles, onDismiss, onRestored, onDraft, turnStop, modelLabel = "Saved model", creating = false, sendError, inputRef, answeringQuestion = false }: SteerComposerProps) {
  const modelChanging = useFleetModelChoice()?.changing ?? false;
  const unresolved = useMemo(
    () => pending.filter((entry) => !NOT_NOTICED.has(entry.state)),
    [pending],
  );
  useRestoreRefusedTextOnMount(unresolved, onRestored);
  // A notice unmounts under its own Resend or Dismiss, so focus goes back to
  // the draft rather than falling to the page.
  const localInput = useRef<HTMLTextAreaElement>(null);
  const draftRef = inputRef ?? localInput;
  return (
    <>
    <ChatComposerFrame id="fleet-steer-composer" label={creating ? NEW_FLEET_LABEL : COMPOSER_LABEL} inputRef={draftRef} disabled={modelChanging}
      input={<FleetAddressInput inline={creating} answeringQuestion={answeringQuestion} inputRef={draftRef} disabled={modelChanging} placeholder={answeringQuestion ? "Reply to the fleet’s question…" : creating ? NEW_FLEET_PLACEHOLDER : PLACEHOLDER} />}
      toolbar={<>
        {answeringQuestion ? null : <div className="flex shrink-0 items-center gap-sm">
          <AddFiles />
          <FleetMentionButton inline={creating} input={draftRef} disabled={modelChanging} />
        </div>}
        <FleetModelSelect label={modelLabel} />
      </>}
      actions={<ComposerActions turnStop={turnStop} draftRef={draftRef} />}>
        <PendingSendNotices entries={unresolved} onResend={onResend} onDismiss={onDismiss} draftRef={draftRef}
          retryLabel={creating ? "Resend" : RETRY_LABEL} sendError={sendError} canResendFiles={canResendFiles} />
        {answeringQuestion && <DraftStarters />}
        <DraftReporter onDraft={onDraft} />
        <ComposerUploadAttachments />

    </ChatComposerFrame>
    <ChatComposerHint />
    {turnStop?.notice ? <Alert variant="destructive" className="mt-sm border-0 bg-transparent p-0 text-label">{turnStop.notice}</Alert> : null}
    </>
  );
}

function ComposerActions({turnStop, draftRef}: {
  turnStop: TurnStop | undefined;
  draftRef: RefObject<HTMLTextAreaElement | null>;
}) {
  const hasDraft = useAuiState(state => !state.composer.isEmpty || !!state.composer.quote);
  const showStop = turnStop?.visible;
  return <>
    {showStop ? <ChatStopButton label={STOP_LABEL} disabled={turnStop.stopping} onClick={turnStop.stop} /> : null}
    {!showStop || hasDraft ? <SendButton draftRef={draftRef} /> : null}
  </>;
}

// A refusal while mounted needs nothing here: the handler rejects with
// `MessageNotSentError` and assistant-ui returns the draft itself. A remount
// starts a fresh composer, so the newest unresolved text comes back from the
// ledger — once per ledger, and only into an empty composer. Once per ledger,
// not once per mount: the ledger is memory-only until the signed-in user is
// known, and the user's own ledger arrives with a new `onRestored`. Older
// entries stay in the notice, each with its own Resend.
function useRestoreRefusedTextOnMount(
  unresolved: readonly PendingSend[],
  onRestored: SteerComposerProps["onRestored"],
): void {
  const aui = useAui();
  const restoredFor = useRef<SteerComposerProps["onRestored"] | null>(null);
  useEffect(() => {
    if (restoredFor.current === onRestored) return;
    restoredFor.current = onRestored;
    const newest = unresolved.at(-1);
    if (newest === undefined || newest.hasFiles) return;
    const composer = aui.composer();
    if (!composer.getState().isEmpty) return;
    composer.setText(newest.text);
    onRestored(newest.operationId, newest.text);
  }, [aui, onRestored, unresolved]);
}

/*
 * Send is an icon, and the word moves to the accessible name.
 *
 * A labelled button took ~86px of a 720px composer to say what the arrow says
 * in 36 — and the submit path an operator actually uses is Enter, which
 * `submitMode="enter"` already binds. Both ChatGPT and Claude land on the same
 * shape: measured on chatgpt.com, a 36x36 round icon inset from the right edge
 * of the composer. The name is unchanged for anyone not looking at it: the
 * button still answers to "Send".
 *
 * While the model changes it is disabled. The prop is passed only then: the
 * primitive's slot lets a child's `disabled` override its own, and `false`
 * would enable Send on an empty draft. Length is the daemon's to refuse, and
 * a refused send comes back through the pending-send notice.
 */
function SendButton({ draftRef }: { draftRef: RefObject<HTMLTextAreaElement | null> }) {
  const modelChanging = useFleetModelChoice()?.changing ?? false;
  return (
    <ComposerPrimitive.Send asChild>
      <Button
        type="submit"
        variant="default"
        size="icon-row"
        aria-label={SEND_LABEL}
        className="shrink-0 self-end rounded-full disabled:border-transparent disabled:bg-muted disabled:text-muted-foreground disabled:opacity-100 pointer-coarse:min-h-11 pointer-coarse:min-w-11 [&_svg]:size-4.5"
        onClick={() => draftRef.current?.focus({preventScroll: true})}
        {...(modelChanging ? { disabled: true } : {})}
      >
        <ArrowUpIcon size={18} aria-hidden="true" />
      </Button>
    </ComposerPrimitive.Send>
  );
}

// Its own leaf: it reads the draft, so typing re-renders only this.
function DraftReporter({ onDraft }: Pick<SteerComposerProps, "onDraft">) {
  const draft = useComposerPayload();
  useEffect(() => {
    onDraft(draft);
  }, [draft, onDraft]);
  return null;
}

function useComposerPayload(): string {
  const text = useAuiState(state => state.composer.text);
  const quote = useAuiState(state => state.composer.quote);
  return useMemo(() => fleetComposerText({text, quote}), [text, quote]);
}

type NoticeProps = Pick<SteerComposerProps, "onResend" | "canResendFiles" | "onDismiss"> & {
  draftRef: RefObject<HTMLTextAreaElement | null>;
  retryLabel: string;
  sendError?: string | null;
};

// Capped and scrolled, so a run of unsent messages never pushes the draft out
// of a short footer.
function PendingSendNotices({ entries, ...actions }: { entries: readonly PendingSend[] } & NoticeProps) {
  if (entries.length === 0) return null;
  return (
    <List
      variant="plain"
      aria-label={NOTICES_LABEL}
      className="flex max-h-32 flex-col gap-xs space-y-0 overflow-y-auto"
    >
      {entries.map((entry) => (
        <ListItem key={entry.operationId}>
          <PendingSendNotice entry={entry} {...actions} />
        </ListItem>
      ))}
    </List>
  );
}

// One unresolved send. Resend posts the ledger record under its own operation
// id — never the composer's text — and clears a draft that is exactly that
// text, so Enter cannot send it a second time. A refused send and an
// unconfirmed one read differently, because they are: the server said no to
// the first, and nothing answered for the second. A conflict's id is spent, so
// its button sends the text as a new message rather than offering a Resend
// that could only be refused again.
function PendingSendNotice({ entry, onResend, canResendFiles, onDismiss, draftRef, retryLabel, sendError }: { entry: PendingSend } & NoticeProps) {
  const aui = useAui();
  const draftMatches = useComposerPayload() === entry.text;
  const modelChanging = useFleetModelChoice()?.changing ?? false;
  const filesUnavailable = entry.hasFiles && canResendFiles?.(entry.operationId) === false;
  const textId = useId();
  // Sign-in returns to this fleet, where the notice's Resend is waiting.
  const pathname = usePathname();
  const resend = () => {
    const composer = aui.composer();
    const draft = composer.getState();
    const files = draft.attachments.flatMap(({file}) => file ? [file] : []);
    const matching = entry.hasFiles ? canResendFiles?.(entry.operationId, files) : !draft.attachments.length;
    if (matching && fleetComposerText(draft) === entry.text) {
      if (entry.hasFiles) void composer.clearAttachments();
      composer.setQuote(undefined);
      composer.setText("");
    }
    onResend(entry.operationId);
    draftRef.current?.focus();
  };
  const dismiss = () => {
    onDismiss(entry.operationId);
    draftRef.current?.focus();
  };
  const unconfirmed = entry.state === PENDING_SEND_STATE.UNKNOWN;
  const conflict = entry.state === PENDING_SEND_STATE.CONFLICT;
  return (
    <Alert
      variant={unconfirmed ? "warning" : "destructive"}
      className="items-start gap-md border-0 bg-transparent p-0 text-label text-muted-foreground [&>button]:focus-visible:ring-inset [&>button]:focus-visible:ring-offset-0"
      onDismiss={dismiss}
    >
      <WarningCircleIcon className={cn("mt-xs size-4 shrink-0", unconfirmed ? "text-warning" : "text-destructive")} aria-hidden="true" />
      <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-lg gap-y-xs">
        <span className="min-w-0">
          <span className="block">{sentenceFor(entry)}</span>
          {entry.errorDetail || sendError ? <span className="block wrap-anywhere">{entry.errorDetail ?? sendError}</span> : null}
          {filesUnavailable ? <span className="block">The attachment is unavailable in this tab.</span> : null}
          {draftMatches ? <span id={textId} className="sr-only">{entry.text}</span> :
            <OverflowLabel id={textId} className="text-foreground">{entry.text}</OverflowLabel>}
        </span>
        {entry.state === PENDING_SEND_STATE.SESSION ? (
          <Button asChild type="button" variant="link" size="sm">
            <Link href={signInPath(pathname)}>{SIGN_IN_LABEL}</Link>
          </Button>
        ) : null}
        {filesUnavailable ? null : <Button type="button" variant="link" size="sm" className="min-h-8 px-sm text-primary pointer-coarse:min-h-11"
          disabled={modelChanging} onClick={resend} aria-describedby={textId}>
          {conflict ? SEND_AS_NEW_LABEL : <><ClockClockwiseIcon size={16} aria-hidden="true" />{retryLabel}</>}
        </Button>}
      </div>
    </Alert>
  );
}

function sentenceFor(entry: PendingSend): string {
  switch (entry.state) {
    case PENDING_SEND_STATE.SESSION:
      return SESSION_EXPIRED;
    case PENDING_SEND_STATE.UNKNOWN:
      return SEND_UNCONFIRMED;
    case PENDING_SEND_STATE.CONFLICT:
      return SEND_CONFLICT;
    case PENDING_SEND_STATE.TARGET_MISSING:
      return `${recipientLabel(entry.text)} was not found in this workspace. Check the name or choose a fleet with @, then send again.`;
    case PENDING_SEND_STATE.TARGET_INACTIVE:
      return `${recipientLabel(entry.text)} is not active. Choose an active fleet with @, then send again.`;
    default:
      return SEND_FAILED;
  }
}

function recipientLabel(text: string): string {
  const address = parseChatAddress(text);
  return address ? `Fleet @${address.name}` : "This fleet";
}

// The question supplies free text. Offer editable starts without guessing the answer.
const PREFERENCE = "My preference is ";
const DETAILS = "Could you explain the options and trade-offs?";

function DraftStarters() {
  const replaceable = useAuiState(({composer}) => composer.isEmpty || composer.text === PREFERENCE || composer.text === DETAILS);
  if (!replaceable) return null;
  return <div className="flex flex-wrap gap-sm pb-sm">
    <ThreadPrimitive.Suggestion prompt={PREFERENCE} send={false} asChild>
      <Button variant="outline" size="sm">My preference…</Button>
    </ThreadPrimitive.Suggestion>
    <ThreadPrimitive.Suggestion prompt={DETAILS} send={false} asChild>
      <Button variant="outline" size="sm">Ask for details</Button>
    </ThreadPrimitive.Suggestion>
  </div>;
}
