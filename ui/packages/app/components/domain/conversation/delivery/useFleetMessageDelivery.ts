"use client";

import { fleetMessageText as extractMessageText, RETRIED_REQUEST } from "@/lib/chat-message-text";
export { fleetMessageText as extractMessageText } from "@/lib/chat-message-text";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useRouter } from "next/navigation";
import { MessageNotSentError, type AppendMessage } from "@assistant-ui/react";

import { PENDING_SEND_STATE, type PendingSendOutcome, type PendingSendWriters } from "./useFleetPendingSends";
import { outcomeOf, releaseRoute, routeOf } from "./useFleetMessageRoute";
import type { useFleetTurnStream } from "../stream/useFleetTurnStream";
import { postSteer } from "@/lib/api/fleet-steer";
import { messageFiles, sameFiles } from "@/lib/api/message-files";
import { STEER_DISPOSITION, type SteerAccepted } from "@/lib/api/fleets-types";
import { ACTOR } from "@/lib/turns/turn-summary";
import { mintOperationId } from "@/lib/streaming/operation-id";
import { SEND_MARK, sendMarks } from "@/lib/streaming/send-marks";
import { workspacePath } from "@/lib/workspace-routes";

// Placeholder actor on an optimistic row until the stream's matching
// `TURN_RECEIVED` lands and reconciliation replaces it with the real
// authenticated principal.
const OPTIMISTIC_ACTOR = ACTOR.PENDING_STEER;
const settledEitherWay = (): void => undefined;
/** How long a send has, from Send to its end. Longer than the steer route's
 * own worst case — its retry deadline plus one attempt's timeout, the ordering
 * a test pins — so a slow send that is still alive is not abandoned. */
export const SEND_TIMEOUT_MS = 30_000;

// One queue per fleet, in module state, so a composer that remounts mid-send
// queues behind the send still out instead of overtaking it.
const DELIVERY_TAILS = new Map<string, Promise<void>>();

type StreamApi = ReturnType<typeof useFleetTurnStream>;
type DeliveryCtx = {
  workspaceId: string;
  fleetId: string;
  /** The open fleet's saved name: a message addressed to it is sent here. */
  fleetName: string;
  /** Opens a fleet's chat: where a message addressed to that fleet went. */
  openFleet: (fleetId: string) => void;
  /** The actor the daemon names this viewer's sends under, when known. */
  sentAs?: string;
  retryAccepted?: (original: string, retry: string) => void;
  appendOptimistic: StreamApi["appendOptimistic"];
  reconcileOptimistic: StreamApi["reconcileOptimistic"];
  discardOptimistic: StreamApi["discardOptimistic"];
  writers: PendingSendWriters;
};

/** A failed send's text and id, the ledger it belongs to, and what the
 * composer has done with it since: shown it, and emptied it after. */
type Restored = {
  operationId: string;
  text: string;
  // The composer owns the bytes after dismissal, even when only the file is removed.
  files: readonly WeakRef<File>[];
  ledger: PendingSendWriters;
  spent: boolean;
  shown: boolean;
  cleared: boolean;
  restoreRoute?: () => void;
};
type HeldFiles = { owner: PendingSendWriters; sends: ReadonlyMap<string, readonly File[]> };
const NO_FILES: HeldFiles["sends"] = new Map();

export type MessageDelivery = {
  /** assistant-ui's `onNew`: a message the composer submitted. */
  onNew: (msg: AppendMessage) => Promise<void>;
  /** A ledger entry sent again: under its own operation id, or under a new
   * one when the daemon refused that id as another message's. The send
   * reports through the ledger, so a click has nothing to await. */
  resend: (operationId: string) => void;
  /** The composer put this send's text back on mount. */
  noteRestored: (operationId: string, text: string) => void;
  /** The composer's draft changed: whether a failed send's text came back. */
  noteDraft: (text: string) => void;
  heldFilesFor: (operationId: string) => readonly File[] | undefined;
  dismiss: (operationId: string) => void;
};

export function useMessageDelivery(ctx: DeliveryCtx): MessageDelivery {
  const { writers, workspaceId } = ctx;
  const {deliver, heldFilesFor, releaseFiles} = useFileDelivery(ctx);
  const { take, forget, remember, noteDraft, dismissDraft } = useRestoredDraft(writers);
  const dismiss = useCallback((id: string) => {
    dismissDraft(id, releaseRoute(workspaceId, id));
    releaseFiles(id);
    writers.dismiss(id);
  }, [dismissDraft, releaseFiles, workspaceId, writers]);
  const sends = useRef(0);

  const onNew = useCallback(async (msg: AppendMessage) => {
    // Transcript retries never submitted the draft. They get a fresh operation
    // and cannot displace even an in-flight composer send's recovery.
    const original = msg.metadata.custom[RETRIED_REQUEST];
    const send = original ? undefined : ++sends.current;
    const text = extractMessageText(msg);
    const files = messageFiles(msg);
    if (!text && !files.length) return;
    // Empty captions and duplicate filenames are common. Only the actual returned draft can retire its conflict.
    const back = send === undefined ? null : take();
    const restored = back?.text === text && back.ledger === writers && sameFiles(back.files.map(file => file.deref()), files) ? back : null;
    const operationId = restored && !restored.spent ? restored.operationId : mintOrNull();
    if (operationId === null) throw new MessageNotSentError();
    restored?.restoreRoute?.();
    if (restored?.spent) dismiss(restored.operationId);
    if (await deliver(operationId, text, files, typeof original === "string" ? original : undefined)) return;
    // Only the latest refusal returns to the draft. Retyping older words starts a fresh operation.
    if (sends.current === send) remember(operationId, text, files);
    throw new MessageNotSentError();
  }, [deliver, writers, take, remember, dismiss]);

  const resend = useCallback((operationId: string) => {
    const entry = writers.find(operationId);
    if (entry === undefined) return;
    const files = heldFilesFor(operationId);
    if (entry.hasFiles && files === undefined) return;
    const spent = entry.state === PENDING_SEND_STATE.CONFLICT;
    const sendAs = spent ? mintOrNull() : operationId;
    if (sendAs === null) return;
    if (spent) dismiss(operationId);
    else forget(operationId);
    void deliver(sendAs, entry.text, files);
  }, [deliver, writers, forget, heldFilesFor, dismiss]);

  return useMemo(
    () => ({ onNew, resend, noteRestored: remember, noteDraft, heldFilesFor, dismiss }),
    [onNew, resend, remember, noteDraft, heldFilesFor, dismiss],
  );
}

// Keep bytes local to the owner. Both composer and notice retries transfer their
// handles to the new operation until an acknowledgement or explicit dismissal.
function useFileDelivery(ctx: DeliveryCtx) {
  const send = useSerializedDelivery(ctx);
  const {writers} = ctx;
  const [held, setHeld] = useState<HeldFiles>();
  const fileSends = held?.owner === writers ? held.sends : NO_FILES;
  const heldFilesFor = useCallback((id: string) => fileSends.get(id), [fileSends]);
  const releaseFiles = useCallback((id: string) => {
    setHeld(previous => {
      if (previous?.owner !== writers || !previous.sends.has(id)) return previous;
      const sends = new Map(previous.sends);
      sends.delete(id);
      return {owner: writers, sends};
    });
  }, [writers]);
  const deliver = useCallback(async (id: string, text: string, files?: readonly File[], original?: string) => {
    if (!files?.length) return send(id, text, undefined, original);
    setHeld(previous => {
      const sends = new Map(previous?.owner === writers ? previous.sends : NO_FILES);
      return {owner: writers, sends: sends.set(id, files)};
    });
    const accepted = await send(id, text, files);
    if (accepted) releaseFiles(id);
    return accepted;
  }, [writers, send, releaseFiles]);
  return {deliver, heldFilesFor, releaseFiles};
}

/** Opens a fleet's chat in this workspace: the `openFleet` a thread hands its delivery. */
export function useOpenFleet(workspaceId: string, originFleetId?: string): (fleetId: string) => void {
  const router = useRouter();
  // Read when a send lands: the send callbacks close over this, and keep one
  // identity for the thread whatever identity the router object has.
  const latest = useRef(router);
  useEffect(() => { latest.current = router; }, [router]);
  const origin = `${workspaceId}/${originFleetId ?? ""}`;
  const current = useRef<string | null>(origin);
  useEffect(() => {
    current.current = origin;
    return () => {current.current = null;};
  }, [origin]);
  return useCallback((fleetId: string) => {
    if (current.current === origin) latest.current.push(workspacePath(workspaceId, `fleets/${encodeURIComponent(fleetId)}`));
  }, [origin, workspaceId]);
}

// The draft a failure put back, and the id it was sent under. Only that draft,
// sent unchanged, reuses the id: the same words typed later are a new message,
// and an old id would replay an old turn and run nothing.
function useRestoredDraft(writers: PendingSendWriters) {
  const restored = useRef<Restored | null>(null);

  /** The recovery, if any, handed to the send that reads it — and ended. */
  const take = useCallback((): Restored | null => {
    const back = restored.current;
    restored.current = null;
    return back;
  }, []);

  const forget = useCallback((operationId: string) => {
    if (restored.current?.operationId === operationId) restored.current = null;
  }, []);

  const remember = useCallback((operationId: string, text: string, files: readonly File[] = []) => {
    const spent = writers.find(operationId)?.state === PENDING_SEND_STATE.CONFLICT;
    restored.current = {
      operationId, text, files: files.map(file => new WeakRef(file)), spent, ledger: writers, shown: false, cleared: false,
    };
  }, [writers]);

  // An edit ends the recovery: the words the operator puts in the composer
  // are theirs, even the same words put back after a clear. An empty composer
  // ends nothing by itself — a Send empties it before `onNew` reads this, and
  // before the restore lands it is simply empty.
  const noteDraft = useCallback((text: string) => {
    const back = restored.current;
    if (back === null) return;
    if (text.length === 0) back.cleared = back.shown;
    else if (text === back.text && !back.cleared) back.shown = true;
    else restored.current = null;
  }, []);

  // Dismissing the notice leaves the draft in the editor. A 503 can follow a
  // committed POST, so Enter on the unchanged draft must retry the same send.
  const dismissDraft = useCallback((id: string, restoreRoute: Restored["restoreRoute"]) => {
    const back = restored.current;
    if (back?.operationId !== id) return;
    const entry = writers.find(id);
    if (entry?.state === PENDING_SEND_STATE.UNKNOWN) back.restoreRoute = restoreRoute;
    else restored.current = null;
  }, [writers]);

  return { take, forget, remember, noteDraft, dismissDraft };
}

// One send: recorded, painted, then POSTed behind the fleet's previous send.
// Removing the browser-side queue let two rapid submissions race: their POSTs
// could reach the server out of submission order, so "stop" could be assigned
// an earlier turn id than the "deploy" it was meant to follow.
function useSerializedDelivery(ctx: DeliveryCtx) {
  const { workspaceId, fleetId, fleetName, sentAs, appendOptimistic, discardOptimistic, writers } = ctx;
  const acknowledged = useAcknowledgement(ctx);
  return useCallback(
    (operationId: string, text: string, files?: readonly File[], original?: string): Promise<boolean> => {
      // A document lost before acknowledgement leaves a recoverable send.
      writers.begin({ operationId, text, submittedAtMs: Date.now(), ...(files?.length ? {hasFiles: true} : {}) });
      sendMarks.mark(SEND_MARK.SEND, operationId);
      const tempId = files?.length
        ? appendOptimistic(text, OPTIMISTIC_ACTOR, sentAs, files.map((file, index) => ({
          id: `${operationId}:${index}`, name: file.name, size_bytes: file.size, media_type: file.type,
        })))
        : appendOptimistic(text, OPTIMISTIC_ACTOR, sentAs);
      // Queue time counts toward the original submission's deadline.
      const deadline = startDeadline();
      let dispatched = false;
      let over = false;
      const ended = (outcome: PendingSendOutcome, detail?: string): boolean => {
        over = true;
        discardOptimistic(tempId);
        if (detail === undefined) writers.fail(operationId, outcome);
        else writers.fail(operationId, outcome, detail);
        return false;
      };
      // An expired queued send never reached the daemon.
      const unsent = (): boolean => (over ? false : ended(PENDING_SEND_STATE.REFUSED));
      const send = async (): Promise<boolean> => {
        if (deadline.passed()) return unsent();
        dispatched = true;
        try {
          const route = await within(deadline, routeOf(text, { workspaceId, fleetId, fleetName }, operationId, deadline.signal, Boolean(files?.length)));
          if (route === null) return ended(PENDING_SEND_STATE.UNKNOWN);
          if (!route.ok) return ended(route.outcome);
          const result = await within(deadline, files?.length
            ? postSteer(workspaceId, route.fleetId, route.words, operationId, deadline.signal, files)
            : postSteer(workspaceId, route.fleetId, route.words, operationId, deadline.signal));
          if (result === null) return ended(PENDING_SEND_STATE.UNKNOWN);
          if (result.ok) return acknowledged(operationId, tempId, result.data, route.fleetId, original);
          return ended(outcomeOf(result), files?.length ? result.error : undefined);
        } finally {
          deadline.clear();
        }
      };
      const slot = enqueue(`${workspaceId}:${fleetId}`, send);
      return Promise.race([slot, deadline.expired.then(() => (dispatched ? slot : unsent()))]);
    },
    [workspaceId, fleetId, fleetName, sentAs, appendOptimistic, discardOptimistic, writers, acknowledged],
  );
}

// The daemon's 202. Settled before the cosmetic reconcile: the daemon holds
// it, whatever the painting does next. Words another fleet took are its
// thread's to show, so this one drops its copy and the page opens that chat.
function useAcknowledgement({ retryAccepted, workspaceId, fleetId, reconcileOptimistic, discardOptimistic, openFleet, writers }: DeliveryCtx) {
  return useCallback(
    (operationId: string, tempId: string, accepted: SteerAccepted, target: string, original?: string): boolean => {
      writers.settle(operationId);
      releaseRoute(workspaceId, operationId);
      // Before the reconcile, which lets this send's held frames land.
      sendMarks.mark(SEND_MARK.ACCEPTED, operationId, accepted.turn_id);
      if (target !== fleetId) {
        discardOptimistic(tempId);
        openFleet(target);
        return true;
      }
      const foldedInto = accepted.disposition === STEER_DISPOSITION.FOLDED ? accepted.folded_into_turn_id : null;
      if (original && !foldedInto) retryAccepted?.(original, accepted.turn_id);
      reconcileOptimistic(tempId, accepted.turn_id, accepted.replayed, foldedInto);
      return true;
    },
    [retryAccepted, workspaceId, fleetId, reconcileOptimistic, discardOptimistic, openFleet, writers],
  );
}

// `send` reports its own failure through the ledger. The tail settles either
// way, so a throw after the acknowledgement cannot stall every later send on
// this fleet — the next message always gets its slot.
function enqueue(key: string, send: () => Promise<boolean>): Promise<boolean> {
  const slot = (DELIVERY_TAILS.get(key) ?? Promise.resolve()).then(send);
  const tail = slot.then(settledEitherWay, settledEitherWay);
  DELIVERY_TAILS.set(key, tail);
  void tail.then(() => {
    if (DELIVERY_TAILS.get(key) === tail) DELIVERY_TAILS.delete(key);
  });
  return slot;
}

type Deadline = { signal: AbortSignal; expired: Promise<null>; passed: () => boolean; clear: () => void };

// A send's clock: when it runs out it aborts the request on the wire, and
// `expired` ends a send that is still waiting for its turn. `passed` reads the
// time as well as the abort: of two timers due in the same instant the second
// fires after the first one's work, which would otherwise dispatch a send
// whose time is already up.
function startDeadline(): Deadline {
  const controller = new AbortController();
  const endsAtMs = Date.now() + SEND_TIMEOUT_MS;
  const timer = setTimeout(() => controller.abort(), SEND_TIMEOUT_MS);
  const expired = new Promise<null>((resolve) => {
    controller.signal.addEventListener("abort", () => resolve(null), { once: true });
  });
  const passed = () => controller.signal.aborted || Date.now() >= endsAtMs;
  return { signal: controller.signal, expired, passed, clear: () => clearTimeout(timer) };
}

// The lookup's or the steer's answer, or null when none came before the clock
// ran out. Whatever the transport does with the abort, the send ends with it.
function within<T>(deadline: Deadline, answer: Promise<T>): Promise<T | null> {
  return Promise.race([answer.catch(() => null), deadline.expired]);
}

// A fresh operation id, or null on a platform with no generator: the send is
// then not made.
function mintOrNull(): string | null {
  try {
    return mintOperationId();
  } catch {
    return null;
  }
}
