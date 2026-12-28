"use client";

import { UPLOAD_UNAVAILABLE } from "@/lib/errors";
import { sameFiles } from "@/lib/api/message-files";
import type { TurnStop } from "./useTurnStop";
import { FleetAddressInput } from "./FleetAddressInput";
import { useEffect, useId, useMemo, useRef, type ReactNode, type RefObject } from "react";
import Link from "next/link";
import { usePathname } from "next/navigation";
import { ComposerPrimitive, useAui, useAuiState } from "@assistant-ui/react";
import { Alert, Button, List, ListItem, cn } from "@agentsfleet/design-system";
import { ArrowUpIcon, ClockClockwiseIcon, WarningCircleIcon } from "@phosphor-icons/react/ssr";
import { PENDING_SEND_STATE, type PendingSend } from "../delivery/useFleetPendingSends";
import { signInPath } from "@/lib/auth/sign-in-redirect";
import { fleetComposerText } from "@/lib/chat-message-text";
import { readTaskQuote, splitTaskReply, taskQuote } from "@/lib/task-quote";
import { useCurrentTask } from "@/components/domain/tasks/TaskReply";
import { parseChatAddress } from "@/lib/chat-address";
import { ChatComposerFrame, ChatComposerHint } from "../../shared/chat/ChatComposerFrame";
import { ChatStopButton } from "@/components/domain/shared/chat/ChatStopButton";
import { useFleetModelChoice } from "../../models/FleetModelContext";
import { FleetMentionButton } from "./FleetMentionButton";
import { FleetModelSelect } from "../../models/FleetModelSelect";
import { SendingNotices } from "./SendingNotices";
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
// In flight (`SendingNotices` lists those), or dismissed: neither failed.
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
  heldFilesFor?: (operationId: string) => readonly File[] | undefined;
  onDismiss: (operationId: string) => void;
  /** The composer put this send's text back on mount, so a Send of it unchanged is that send again. */
  onRestored: (operationId: string, text: string) => void;
  /** Every draft the composer holds, so a failed send's id follows only its own returned text. */
  onDraft: (text: string) => void;
  /** Stop for the turn this fleet is working on; absent where no turn can be stopped. */
  turnStop?: TurnStop;
  /** The message creates the fleet: there is no fleet yet to upload to or address from. */
  creating?: boolean;
  /** Flush narrow bar rendered directly above the composer frame (New fleet only). */
  beforeComposer?: ReactNode;
  sendError?: string | null;
  answeringQuestion?: boolean;
};

export function SteerComposer({ pending, onResend, heldFilesFor, onDismiss, onRestored, onDraft, turnStop, modelLabel = "Saved model", creating = false, beforeComposer, sendError, inputRef, answeringQuestion = false }: SteerComposerProps) {
  const modelChanging = useFleetModelChoice()?.changing ?? false;
  const warning = useTaskReplyWarning(answeringQuestion);
  const unresolved = useMemo(
    () => pending.filter((entry) => !NOT_NOTICED.has(entry.state)),
    [pending],
  );
  useRestoreRefusedTextOnMount(unresolved, onRestored);
  // A notice unmounts under its own Resend or Dismiss, so focus goes back to
  // the draft rather than falling to the page.
  const localInput = useRef<HTMLTextAreaElement>(null);
  const draftRef = inputRef ?? localInput;
  const attachmentTools = answeringQuestion ? null : (
    <div className="flex shrink-0 items-center gap-sm">
      <AddFiles />
      <FleetMentionButton inline={creating} input={draftRef} disabled={modelChanging} />
    </div>
  );
  return (
    <>
    {beforeComposer}
    <ChatComposerFrame id="fleet-steer-composer" label={creating ? NEW_FLEET_LABEL : COMPOSER_LABEL} inputRef={draftRef} disabled={modelChanging}
      input={<FleetAddressInput blockSend={Boolean(warning)} inline={creating} answeringQuestion={answeringQuestion} inputRef={draftRef} disabled={modelChanging} placeholder={answeringQuestion ? "Reply to the fleet’s question…" : creating ? NEW_FLEET_PLACEHOLDER : PLACEHOLDER} />}
      toolbar={creating ? <><FleetModelSelect label={modelLabel} />{attachmentTools}</> : <>{attachmentTools}<FleetModelSelect label={modelLabel} /></>}
      actions={<ComposerActions turnStop={turnStop} draftRef={draftRef} blocked={Boolean(warning)} />}>
        {warning && <p role="alert" className="text-label text-muted-foreground">{warning}</p>}
        <SendingNotices entries={pending} heldFilesFor={heldFilesFor} draftRef={draftRef} />
        <PendingSendNotices entries={unresolved} onResend={onResend} onDismiss={onDismiss} draftRef={draftRef}
          retryLabel={creating ? "Resend" : RETRY_LABEL} sendError={sendError} heldFilesFor={heldFilesFor} />
        <DraftReporter onDraft={onDraft} />
        <ComposerUploadAttachments />

    </ChatComposerFrame>
    <ChatComposerHint />
    {turnStop?.notice ? <Alert variant="destructive" className="mt-sm border-0 bg-transparent p-0 text-label">{turnStop.notice}</Alert> : null}
    </>
  );
}

function useTaskReplyWarning(answeringQuestion: boolean) {
  const quote = readTaskQuote(useAuiState(state => state.composer.quote?.text));
  const task = useCurrentTask(quote?.id);
  const addressed = useAuiState(state => Boolean(quote && parseChatAddress(state.composer.text)));
  if (!quote) return;
  if (answeringQuestion) return "Cancel the task reply to answer the fleet’s question.";
  if (addressed) return "Remove the @address to reply to this task, or cancel the task reply.";
  if (!task) return "This task is unavailable. Cancel the task reply to send a regular message.";
}

function ComposerActions({turnStop, draftRef, blocked}: {
  blocked: boolean;
  turnStop: TurnStop | undefined;
  draftRef: RefObject<HTMLTextAreaElement | null>;
}) {
  const hasDraft = useAuiState(state => !state.composer.isEmpty || !!state.composer.quote);
  return turnStop?.visible && !hasDraft
    ? <ChatStopButton label={STOP_LABEL} disabled={turnStop.stopping} onClick={turnStop.stop} />
    : <SendButton draftRef={draftRef} blocked={blocked} />;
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
    if (newest === undefined || newest.retry || newest.hasFiles || newest.uploadIds?.length) return;
    const composer = aui.composer();
    if (!composer.getState().isEmpty || composer.getState().quote) return;
    const task = splitTaskReply(newest.text);
    if (task) composer.setQuote(taskQuote(task));
    composer.setText(task?.text ?? newest.text);
    onRestored(newest.operationId, newest.text);
  }, [aui, onRestored, unresolved]);
}

function SendButton({draftRef, blocked}: {draftRef: RefObject<HTMLTextAreaElement | null>; blocked: boolean}) {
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
        {...(modelChanging || blocked ? {disabled: true} : {})}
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

type NoticeProps = Pick<SteerComposerProps, "onResend" | "heldFilesFor" | "onDismiss"> & {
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
      tabIndex={0}
      className="flex max-h-32 flex-col gap-xs space-y-0 overflow-y-auto focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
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
function PendingSendNotice({ entry, onResend, heldFilesFor, onDismiss, draftRef, retryLabel, sendError }: { entry: PendingSend } & NoticeProps) {
  const aui = useAui();
  const modelChanging = useFleetModelChoice()?.changing ?? false;
  const task = splitTaskReply(entry.text);
  const active = useCurrentTask(task?.id);
  const held = heldFilesFor?.(entry.operationId);
  const filesUnavailable = entry.hasFiles && !held?.length;
  const textId = useId();
  const pathname = usePathname();
  const resend = () => {
    const composer = aui.composer();
    const draft = composer.getState();
    const files = draft.attachments.flatMap(({file}) => file ? [file] : []);
    const matching = held?.length ? sameFiles(held, files) : !draft.attachments.length;
    if (!entry.retry && matching && fleetComposerText(draft) === entry.text) {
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
      <WarningCircleIcon className={cn("mt-xs size-4 shrink-0", unconfirmed ? "text-attention" : "text-fleet-failure")} aria-hidden="true" />
      <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-lg gap-y-xs">
        <PendingPreview entry={entry} sendError={sendError} held={held} filesUnavailable={filesUnavailable} textId={textId} />
        {entry.state === PENDING_SEND_STATE.SESSION ? (
          <Button asChild type="button" variant="link" size="sm">
            <Link href={signInPath(pathname)}>{SIGN_IN_LABEL}</Link>
          </Button>
        ) : null}
        {filesUnavailable ? null : <Button type="button" variant="link" size="sm" className="min-h-8 px-sm text-primary pointer-coarse:min-h-11"
          disabled={modelChanging || Boolean(task && !active)} onClick={resend} aria-describedby={textId}>
          {conflict ? SEND_AS_NEW_LABEL : <><ClockClockwiseIcon size={16} aria-hidden="true" />{retryLabel}</>}
        </Button>}
      </div>
    </Alert>
  );
}

function PendingPreview({entry, sendError, held, filesUnavailable, textId}: {
  entry: PendingSend; sendError?: string | null; held?: readonly File[]; filesUnavailable?: boolean; textId: string;
}) {
  const draftMatches = useComposerPayload() === entry.text;
  if (held?.length && entry.errorDetail === UPLOAD_UNAVAILABLE) return <span id={textId} className="min-w-0 wrap-anywhere">
    Couldn’t upload{" "}
    <bdi className="text-foreground">{held.map(file => file.name).join(", ")}</bdi>.
    <span className="block">Your draft is saved in this tab.</span>
    {!draftMatches && <span className="block whitespace-pre-wrap text-foreground">{entry.text}</span>}
  </span>;
  return <span className="min-w-0">
    <span className="block">{sentenceFor(entry)}</span>
    {entry.errorDetail || sendError ? <span className="block wrap-anywhere">{entry.errorDetail ?? sendError}</span> : null}
    {filesUnavailable ? <span className="block">Files are unavailable in this tab. Attach the original files again to send a new message.</span> : null}
    <span id={textId} className="block wrap-anywhere text-foreground">
      <span className={draftMatches ? "sr-only" : "block whitespace-pre-wrap"}>{entry.text}</span>
      {held?.length ? <span className="block">{held.map(file => file.name).join(", ")}</span> : null}
    </span>
  </span>;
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
      return `${recipientLabel(entry)} was not found in this workspace. Check the name or choose a fleet with @, then send again.`;
    case PENDING_SEND_STATE.TARGET_INACTIVE:
      return `${recipientLabel(entry)} is not active. Choose an active fleet with @, then send again.`;
    default:
      return SEND_FAILED;
  }
}

function recipientLabel(entry: PendingSend): string {
  const address = !entry.retry && parseChatAddress(entry.text);
  return address ? `Fleet @${address.name}` : "This fleet";
}
