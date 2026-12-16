"use client";

import { fleetMessageText as extractMessageText } from "@/lib/chat-message-text";
export { fleetMessageText as extractMessageText } from "@/lib/chat-message-text";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useRouter } from "next/navigation";
import { MessageNotSentError, type AppendMessage } from "@assistant-ui/react";

import { PENDING_SEND_STATE, type PendingSendOutcome, type PendingSendWriters } from "./useFleetPendingSends";
import { outcomeOf, releaseRoute, routeOf } from "./useFleetMessageRoute";
import type { useFleetTurnStream } from "../stream/useFleetTurnStream";
import { postSteer } from "@/lib/api/fleet-steer";
import { messageImages, type MessageImage } from "@/lib/api/message-images";
import { STEER_DISPOSITION, type SteerAccepted } from "@/lib/api/fleets-types";
import { ACTOR } from "@/lib/turns/turn-summary";
import { mintOperationId } from "@/lib/streaming/operation-id";
import { SEND_MARK, sendMarks } from "@/lib/streaming/send-marks";
import { reconcileRecentFleet } from "@/lib/api/use-recent-page";
import { workspacePath } from "@/lib/workspace-routes";
import { ERROR_CODE } from "@/lib/errors";

// The tail of the steer delivery chain, lifted out of `FleetThread` at its
// length cap. Every send is one operation: named before the optimistic append,
// held in the fleet's ledger until the daemon's 202 is reconciled, and sent
// again under the same name by Resend, so the daemon answers the first
// turn instead of running a second. A send that fails leaves the thread;
// its text goes back to the composer the way Claude.ai does it — the handler
// rejects with assistant-ui's `MessageNotSentError` and the composer restores
// the draft it cleared — and its ledger entry keeps the recovery.
//
// Every send ends within `SEND_TIMEOUT_MS` of Send. One still queued behind an
// earlier send by then never left the tab: it ends not sent, and its text comes
// back. One on the wire is aborted and ends unknown, with Resend under the same
// id. A reused id the daemon refuses as another message's ends in `conflict`,
// and its text goes out again only under a new id.
//
// A message that opens with an address (`lib/chat-address.ts`) names its fleet.
// Addressed to this fleet by its own name, it is sent here without the address;
// to another, the name resolves first, the words go there, and the page opens
// that fleet's chat. The ledger keeps the words as typed, so every delivery, a
// Resend's included, reads the address again and never posts them here. A
// Resend goes to the fleet its first attempt resolved to, even if the name was
// renamed or taken since (`useFleetMessageRoute.ts`).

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
  appendOptimistic: StreamApi["appendOptimistic"];
  reconcileOptimistic: StreamApi["reconcileOptimistic"];
  discardOptimistic: StreamApi["discardOptimistic"];
  writers: PendingSendWriters;
};

/** A failed send's text and id, the ledger it belongs to, and what the
 * composer has done with it since: shown it, and emptied it after. */
type Restored = { operationId: string; text: string; ledger: PendingSendWriters; shown: boolean; cleared: boolean };
type HeldImages = { owner: PendingSendWriters; sends: ReadonlyMap<string, readonly MessageImage[]> };
const NO_IMAGES: HeldImages["sends"] = new Map();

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
  canResendImage: (operationId: string) => boolean;
  dismiss: (operationId: string) => void;
};

export function useMessageDelivery(ctx: DeliveryCtx): MessageDelivery {
  const deliver = useSerializedDelivery(ctx);
  const { writers } = ctx;
  // Only the operation and its attachment marker outlive this conversation in
  // local storage. Keep the bytes in memory while this composer owns them.
  const [heldImages, setHeldImages] = useState<HeldImages>();
  const imageSends = heldImages?.owner === writers ? heldImages.sends : NO_IMAGES;
  const holdImages = useCallback((id: string, images?: readonly MessageImage[]) => {
    setHeldImages(previous => {
      const held = previous?.owner === writers ? previous.sends : NO_IMAGES;
      if (!images && !held.has(id)) return previous;
      const sends = new Map(held);
      if (images) sends.set(id, images); else sends.delete(id);
      return {owner: writers, sends};
    });
  }, [writers]);
  const canResendImage = useCallback((id: string) => imageSends.has(id), [imageSends]);
  const dismiss = useCallback((id: string) => {
    holdImages(id);
    writers.dismiss(id);
  }, [holdImages, writers]);
  const { take, forget, remember, noteDraft } = useRestoredDraft(writers);
  // Every submit the composer made, counted the way assistant-ui counts them:
  // it returns a failed send's draft only when no newer send started since.
  const sends = useRef(0);

  const onNew = useCallback(
    async (msg: AppendMessage) => {
      const send = ++sends.current;
      const text = extractMessageText(msg);
      if (text.length === 0) return;
      const images = messageImages(msg);
      const back = take();
      const operationId = !images.length && back?.text === text && back.ledger === writers ? back.operationId : mintOrNull();
      if (operationId === null) throw new MessageNotSentError();
      dismissConflictsOf(writers, text);
      if (images.length) holdImages(operationId, images);
      if (await deliver(operationId, text, images)) {
        if (images.length) holdImages(operationId);
        return;
      }
      // The retry notice owns the full image message and its operation.
      if (images.length) return;
      // A draft assistant-ui did not return is not this send's to reuse: the
      // same words typed later are a new message.
      if (sends.current === send) remember(operationId, text);
      throw new MessageNotSentError();
    },
    [deliver, writers, take, remember, holdImages],
  );

  const resend = useCallback(
    (operationId: string) => {
      const entry = writers.find(operationId);
      if (entry === undefined) return;
      const images = imageSends.get(operationId);
      if (entry.hasImages && images === undefined) return;
      // Resent from the notice: the composer's copy is no longer a recovery.
      forget(operationId);
      // A conflict's id is spent: it is dismissed, and the text goes out as new.
      const spent = entry.state === PENDING_SEND_STATE.CONFLICT;
      const sendAs = spent ? mintOrNull() : operationId;
      if (sendAs === null) return;
      if (spent) dismiss(operationId);
      if (images?.length) holdImages(sendAs, images);
      void deliver(sendAs, entry.text, images).then(accepted => {
        if (accepted && images?.length) holdImages(sendAs);
      });
    },
    [deliver, writers, forget, imageSends, holdImages, dismiss],
  );

  return useMemo(
    () => ({ onNew, resend, noteRestored: remember, noteDraft, canResendImage, dismiss }),
    [onNew, resend, remember, noteDraft, canResendImage, dismiss],
  );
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

  // A conflict's id already names another message, so its draft is never
  // remembered under it.
  const remember = useCallback((operationId: string, text: string) => {
    const spent = writers.find(operationId)?.state === PENDING_SEND_STATE.CONFLICT;
    restored.current = spent ? null : { operationId, text, ledger: writers, shown: false, cleared: false };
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

  return { take, forget, remember, noteDraft };
}

// One send: recorded, painted, then POSTed behind the fleet's previous send.
// Removing the browser-side queue let two rapid submissions race: their POSTs
// could reach the server out of submission order, so "stop" could be assigned
// an earlier turn id than the "deploy" it was meant to follow.
function useSerializedDelivery(ctx: DeliveryCtx): (operationId: string, text: string, images?: readonly MessageImage[]) => Promise<boolean> {
  const { workspaceId, fleetId, fleetName, sentAs, appendOptimistic, discardOptimistic, writers } = ctx;
  const acknowledged = useAcknowledgement(ctx);
  return useCallback(
    (operationId: string, text: string, images?: readonly MessageImage[]): Promise<boolean> => {
      // The ledger entry is written first: a document that dies between here
      // and the acknowledgement leaves a record the next one can resend.
      writers.begin({ operationId, text, submittedAtMs: Date.now(), ...(images?.length ? {hasImages: true} : {}) });
      sendMarks.mark(SEND_MARK.SEND, operationId);
      const tempId = appendOptimistic(text, OPTIMISTIC_ACTOR, sentAs);
      // The clock starts at Send, not at the send's turn in the queue: a send
      // behind a hung one ends when its own time is up, not a full clock later.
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
      // Out of time before its turn, it never left this tab and the daemon
      // cannot hold it: it ends not sent, once, and its text comes back, as a
      // refusal's does.
      const unsent = (): boolean => (over ? false : ended(PENDING_SEND_STATE.REFUSED));
      const send = async (): Promise<boolean> => {
        if (deadline.passed()) return unsent();
        dispatched = true;
        try {
          const route = await within(deadline, routeOf(text, { workspaceId, fleetId, fleetName }, operationId, deadline.signal));
          if (route === null) return ended(PENDING_SEND_STATE.UNKNOWN);
          if (!route.ok) return ended(route.outcome);
          const result = await within(deadline, images?.length
            ? postSteer(workspaceId, route.fleetId, route.words, operationId, deadline.signal, images)
            : postSteer(workspaceId, route.fleetId, route.words, operationId, deadline.signal));
          if (result === null) return ended(PENDING_SEND_STATE.UNKNOWN);
          if (result.ok) return acknowledged(operationId, tempId, result.data, route.fleetId);
          const imageRefused = result.errorCode === ERROR_CODE.MESSAGE_IMAGE_INVALID
            || result.errorCode === ERROR_CODE.MESSAGE_IMAGE_UNSUPPORTED;
          return ended(outcomeOf(result), imageRefused ? result.error : undefined);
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
function useAcknowledgement({ workspaceId, fleetId, reconcileOptimistic, discardOptimistic, openFleet, writers }: DeliveryCtx) {
  return useCallback(
    (operationId: string, tempId: string, accepted: SteerAccepted, target: string): boolean => {
      writers.settle(operationId);
      releaseRoute(workspaceId, operationId);
      // Before the reconcile, which lets this send's held frames land.
      sendMarks.mark(SEND_MARK.ACCEPTED, operationId, accepted.turn_id);
      reconcileRecentFleet(workspaceId, target);
      if (target !== fleetId) {
        discardOptimistic(tempId);
        openFleet(target);
        return true;
      }
      const foldedInto = accepted.disposition === STEER_DISPOSITION.FOLDED ? accepted.folded_into_turn_id : null;
      reconcileOptimistic(tempId, accepted.turn_id, accepted.replayed, foldedInto);
      return true;
    },
    [workspaceId, fleetId, reconcileOptimistic, discardOptimistic, openFleet, writers],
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

// A conflict's text sent from the composer is that conflict's "Send as new":
// its entry goes, as the notice's own button dismisses it, so the button
// cannot send the same words a second time.
function dismissConflictsOf(writers: PendingSendWriters, text: string): void {
  for (const entry of writers.list()) {
    if (entry.state === PENDING_SEND_STATE.CONFLICT && entry.text === text) writers.dismiss(entry.operationId);
  }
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
