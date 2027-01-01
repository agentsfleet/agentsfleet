import type { TurnUpload } from "@/lib/api/message-files";
import { type TurnRow } from "@/lib/api/turns";
import { directStreamFleetTurnsPath, FRAME_KIND, ROUTED_FRAME_KINDS, streamFleetTurnsUrl } from "@/lib/api/turns-types";
import { latestFigures, type FleetFacts } from "@/lib/turns/run-summary";
import { landFrames, onFrame, recoverGap, type LiveEntry } from "./fleet-stream-dispatch";
import { mergeFacts } from "./fleet-stream-facts";
import { foldRow, optimisticRow, reconcileRows } from "./fleet-stream-optimistic";
import { markUnconfirmedActivity } from "./fleet-stream-context";
import { patchSnapshot, setTurns } from "./fleet-stream-snapshot";
import { ChatConnection } from "./chat-connection";
import { cancelBackfill } from "./fleet-stream-backfill";
import { cancelPendingReconnect } from "./fleet-stream-reconnect";
import { mergeBackfill, parseLiveFrame } from "./fleet-stream-frames";
import {
  disposeReplyStreams,
  markReplyGap,
  readStalledReplies,
  watchReply,
  watchRunningRows,
} from "./fleet-stream-reply-registry";
import {
  CONNECTION_STATUS,
  EMPTY_SNAPSHOT,
  createEntry,
  type Entry,
  type FleetStreamSnapshot,
  type Listener,
} from "./fleet-stream-entry";
export {
  CONNECTION_STATUS,
  type ConnectionStatus,
  type FleetStreamSnapshot,
} from "./fleet-stream-entry";

// Identity-owned subscription registry. One Entry per fleetId; multiple
// React hook instances share it via refcounted subscribe/release. The
// EventSource survives a /dashboard ↔ /fleets/[id] round-trip up to
// IDLE_RELEASE_MS after the last consumer detaches — anything longer
// and we tear down so a never-revisited tab doesn't leak a connection.
//
// The initial turn list is seeded from server-rendered data passed by
// the caller (no client-side backfill GET, no bearer token in the
// browser); live updates ride the cookie-authed SSE route handler. A
// reconnect open — never the initial one — additionally backfills the
// frames published during the outage via the same-origin message history,
// merged through the id-deduping mergeBackfill.


// limit: AP05
const IDLE_RELEASE_MS = 30_000;

// Module-level, not per-entry: a pending send's optimistic row deliberately
// outlives the stream entry, which is torn down after the idle window and
// recreated with fresh state. A per-entry counter restarting at 1 would let a
// stale tempId collide with a new row's id — and a refusal's discard would
// then remove the operator's newest pending message.
let tempCounter = 0;

/** One mounted account, workspace and subject own this registry. */
export class FleetStreams {
  readonly #entries = new Map<string, LiveEntry>();
  readonly #live: boolean;

  constructor(options?: { live?: boolean }) {
    this.#live = options?.live ?? true;
  }

private adopt(workspaceId: string, fleetId: string, initial: TurnRow[]): LiveEntry {
  const entry: LiveEntry = {
    ...createEntry(workspaceId, initial),
    apply: (next, facts, replyTurnId) => setTurns(entry, next, facts, replyTurnId),
    isCurrent: () => this.#entries.get(fleetId) === entry,
  };
  watchRunningRows(entry, initial);
  this.#entries.set(fleetId, entry);
  return entry;
}

private connect(entry: LiveEntry, fleetId: string): void {
  const connection = new ChatConnection({
    url: streamFleetTurnsUrl(entry.workspaceId, fleetId),
    directPath: directStreamFleetTurnsPath(entry.workspaceId, fleetId),
    events: [...ROUTED_FRAME_KINDS, FRAME_KIND.ACCESS_REVOKED],
    onOpen: (recovered) => { if (recovered) recoverGap(entry, fleetId); },
    onInterrupted: () => {
      cancelPendingReconnect(entry.backfillRetry);
      markReplyGap(entry);
      setTurns(entry, markUnconfirmedActivity);
    },
    onHeartbeat: () => readStalledReplies(entry, fleetId, entry.apply, entry.isCurrent, connection.silenceTimeoutMs()),
    onStatus: (connectionStatus) => {
      if (entry.snapshot.connectionStatus !== connectionStatus) patchSnapshot(entry, {connectionStatus});
    },
    onFrame: (name, data) => {
      if (name === FRAME_KIND.ACCESS_REVOKED) {
        entry.sendAccess.abort();
        connection.close(); entry.eventSource = null;
        cancelBackfill(entry);
        disposeReplyStreams(entry);
        const turns = entry.held.revoke(entry.snapshot.turns);
        patchSnapshot(entry, {connectionStatus: CONNECTION_STATUS.REVOKED, historyRecovery: null,
          ...(turns && {turns, workTurns: turns, latest: latestFigures(turns)})});
        return false;
      }
      const frame = parseLiveFrame(data);
      if (!frame) return false;
      if (frame.kind === FRAME_KIND.HELLO && typeof frame.keep_alive_ms === "number") {
        connection.setKeepAliveMs(frame.keep_alive_ms);
      }
      onFrame(entry, fleetId, frame);
      readStalledReplies(entry, fleetId, entry.apply, entry.isCurrent, connection.silenceTimeoutMs());
      return true;
    },
  });
  entry.eventSource = connection;
  connection.start();
}

retryConnection(fleetId: string): void {
  const entry = this.#entries.get(fleetId);
  if (!entry || entry.snapshot.connectionStatus === CONNECTION_STATUS.REVOKED) return;
  if (entry.snapshot.connectionStatus === CONNECTION_STATUS.LIVE && entry.snapshot.historyRecovery === "failed") {
    recoverGap(entry, fleetId);
    return;
  }
  entry.eventSource?.retry();
}

private disconnect(entry: Entry): void {
  if (!entry.eventSource) return;
  cancelBackfill(entry);
  disposeReplyStreams(entry);
  entry.eventSource.close();
  entry.eventSource = null;
  patchSnapshot(entry, { connectionStatus: CONNECTION_STATUS.CONNECTING, historyRecovery: null });
}

private teardown(entry: Entry, fleetId: string): void {
  cancelBackfill(entry);
  disposeReplyStreams(entry);
  if (entry.idleTimer) clearTimeout(entry.idleTimer);
  entry.eventSource?.close(); entry.eventSource = null;
  this.#entries.delete(fleetId);
}

subscribe(
  workspaceId: string,
  fleetId: string,
  initial: TurnRow[],
  listener: Listener,
  options?: { live?: boolean },
): () => void {
  const live = options?.live ?? this.#live;
  let entry = this.#entries.get(fleetId);
  if (!entry) {
    entry = this.adopt(workspaceId, fleetId, initial);
    if (live) this.connect(entry, fleetId);
  } else if (!live) {
    // A permanently archived fleet keeps its local entry for history pagination
    // without holding an SSE connection open.
    this.disconnect(entry);
  } else if (entry.snapshot.connectionStatus === CONNECTION_STATUS.REVOKED) {
    // A new mount is a new request: access may have come back since the stream
    // ended, by a fresh invite. A caller still removed is refused once more
    // with `access_revoked`, so this costs one request per mount, never a loop.
    entry.sendAccess = new AbortController();
    patchSnapshot(entry, { connectionStatus: CONNECTION_STATUS.CONNECTING });
    this.connect(entry, fleetId);
  }
  if (entry.idleTimer) {
    clearTimeout(entry.idleTimer);
    entry.idleTimer = null;
  }
  entry.refCount += 1;
  entry.listeners.add(listener);
  const subscribed = entry;
  return () => {if (subscribed.isCurrent()) this.releaseSubscriber(subscribed, fleetId, listener);};
}

reconcileServerRows(fleetId: string, rows: TurnRow[]): void {
  const entry = this.#entries.get(fleetId);
  if (!entry || rows.length === 0) return;
  setTurns(entry, (prev) => mergeBackfill(prev, rows));
  watchRunningRows(entry, rows);
}

// A server render's word on the fleet, as the page just read it. It overwrites
// what the tail last said — an archive from the header reaches the strip this way,
// since no frame announces a PATCH — and the next frame overwrites it back.
// Whether a render is older than a frame that landed while it was in flight
// is the caller's to decide, from `factsSeq`; `factsSeq` never moves here.
reconcileServerFacts(fleetId: string, facts: FleetFacts): void {
  const entry = this.#entries.get(fleetId);
  if (!entry) return;
  const fleet = mergeFacts(entry.snapshot.fleet, facts);
  if (fleet !== entry.snapshot.fleet) patchSnapshot(entry, { fleet });
}

private releaseSubscriber(entry: LiveEntry, fleetId: string, listener: Listener): void {
  entry.listeners.delete(listener);
  entry.refCount -= 1;
  if (entry.refCount > 0) return;
  entry.idleTimer = setTimeout(() => this.teardown(entry, fleetId), IDLE_RELEASE_MS);
}

answerRendered(fleetId: string, turnId: string, length: number): void {
  this.#entries.get(fleetId)?.replyStreams.get(turnId)?.answerRendered(length);
}

getSnapshot(fleetId: string): FleetStreamSnapshot {
  return this.#entries.get(fleetId)?.snapshot ?? EMPTY_SNAPSHOT;
}

sendAccess(fleetId: string): AbortSignal | undefined {
  return this.#entries.get(fleetId)?.sendAccess.signal;
}

appendOptimistic(
  fleetId: string,
  text: string,
  actor: string,
  sentAs?: string,
  uploads?: readonly TurnUpload[],
): string {
  const entry = this.#entries.get(fleetId);
  if (!entry || entry.snapshot.connectionStatus === CONNECTION_STATUS.REVOKED) return "";
  tempCounter += 1;
  const tempId = `optim-${tempCounter}`;
  setTurns(entry, (prev) => [...prev, optimisticRow(tempId, text, actor, sentAs, uploads)]);
  return tempId;
}

reconcileOptimistic(
  fleetId: string,
  tempId: string,
  realTurnId: string,
  replayed: boolean,
  foldedInto: string | null = null,
): boolean {
  const entry = this.#entries.get(fleetId);
  // A delayed 202 can outlive a revocation or even a new subscription.
  if (!entry || !entry.snapshot.turns.some(turn => turn.id === tempId)) return false;
  if (foldedInto !== null) {
    // The live run took it at its next model call, and that run's report
    // answers it under its own id: the row says it joined the run until then,
    // and its reply is watched like any other send's.
    setTurns(entry, (prev) => foldRow(prev, tempId, realTurnId));
    watchReply(entry, fleetId, realTurnId, entry.apply, entry.isCurrent, false);
    landFrames(entry, fleetId, entry.held.release(entry.snapshot.turns));
    return false;
  }
  const { turns, alreadyComplete, loaded } = reconcileRows(entry.snapshot.turns, tempId, realTurnId);
  setTurns(entry, () => turns);
  // A replay's turn may have run before this page held it, with no frame left
  // to settle its row, so it is read now. One the page held settles from frames.
  watchReply(entry, fleetId, realTurnId, entry.apply, entry.isCurrent, replayed && !loaded);
  landFrames(entry, fleetId, entry.held.release(entry.snapshot.turns));
  return alreadyComplete;
}

// A refused send leaves the thread here. Its text goes back to the composer,
// so the row would only duplicate what the operator is about to resend.
discardOptimistic(fleetId: string, tempId: string): void {
  const entry = this.#entries.get(fleetId);
  if (!entry) return;
  const turns = entry.snapshot.turns.filter(turn => turn.id !== tempId);
  if (turns.length === entry.snapshot.turns.length) return;
  setTurns(entry, () => turns);
  landFrames(entry, fleetId, entry.held.release(entry.snapshot.turns));
}

/** Closes streams and clears every cached reply on identity change or logout. */
close(): void {
  for (const [id, e] of this.#entries.entries()) this.teardown(e, id);
}
}
