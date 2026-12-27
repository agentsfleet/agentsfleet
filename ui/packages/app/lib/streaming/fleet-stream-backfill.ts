import { HistoryPage, type TurnRow, type TurnsPage } from "@/lib/api/turn-history-schema";
import { cancelPendingReconnect, FAST_RECONNECT_ATTEMPTS, retryDelayMs } from "./fleet-stream-reconnect";
import { patchSnapshot } from "./fleet-stream-snapshot";
import { steerMessagesUrl } from "@/lib/api/fleets-types";
import type { Entry } from "./fleet-stream-entry";
import { maxServerCreatedAt } from "./fleet-stream-frames";
import { AGENTSFLEET_TURN_STATUS } from "./fleet-stream-row";

// The reconnect gap-recovery walk. Split out of the registry's lifecycle file
// so that file stays under the LENGTH GATE and the walk is testable without a
// live Entry — it reaches the registry only through the callbacks below.

// A receipt can share a timestamp with the anchor. Read a small overlap and
// let mergeBackfill deduplicate by the stored row's ID.
const BACKFILL_OVERLAP_MS = 2_000;

// Keep diagnostics out of the retry notice shown in the conversation.
export function warnBackfillFailure(detail: unknown): void {
  // oxlint-disable-next-line no-console
  console.warn("fleet-stream backfill failed", detail);
}

// `ok: false` means "do not advance the watermark" — the window is unrecovered
// and the next reconnect must retry it from the same anchor.
type BackfillFailure = {ok: false; permanent?: boolean};
export type BackfillOutcome = {ok: true; watermark: number | null; continuation?: string} | BackfillFailure;

export type BackfillRequest = {
  workspaceId: string;
  fleetId: string;
  /** Newest server-confirmed created_at, or null for a never-seeded fleet. */
  anchorMs: number | null;
  signal?: AbortSignal;
  /** Where the watermark starts when the walk reaches back past it; the anchor otherwise. */
  watermarkMs?: number | null;
  /** False once the owning entry has been torn down mid-flight. */
  stillCurrent: () => boolean;
  /** Every row the walk fetched, all pages in one call, once per walk. */
  onPage: (rows: TurnRow[]) => void;
};

// One page of the same message history the initial chat reads. Its rows carry
// the recorded activity and replies needed to recover from a stream gap.
async function fetchBackfillPage(
  url: string, req: BackfillRequest,
): Promise<TurnsPage | BackfillFailure> {
  const res = await fetch(url, {signal: req.signal, redirect: "manual"});
  if (res.type === "opaqueredirect" || (res.status >= 300 && res.status < 400)) {
    warnBackfillFailure("HTTP 401");
    return {ok: false, permanent: true};
  }
  if (!res.ok) {
    warnBackfillFailure(`HTTP ${res.status}`);
    return res.status >= 500 || res.status === 408 || res.status === 429 ? {ok: false} : {ok: false, permanent: true};
  }
  const page = HistoryPage.safeParse(await res.json());
  if (!page.success || page.data.items.some(row => row.workspace_id !== req.workspaceId || row.fleet_id !== req.fleetId)) {
    warnBackfillFailure("malformed page body");
    return {ok: false, permanent: true};
  }
  return page.data;
}

// Rows arrive newest-first (`created_at DESC`), so the last one is the oldest.
function oldestCreatedAt(rows: TurnRow[]): number | null {
  const last = rows[rows.length - 1];
  return last === undefined ? null : Date.parse(last.created_at);
}

// Recover the frames published while the EventSource was down. Follow the
// message history cursor backwards until the page crosses the overlap.
//
// A never-seeded fleet has no anchor to walk back to, so it takes exactly one
// most-recent page — following the cursor there would drag in all of history.
export async function runBackfill(req: BackfillRequest): Promise<BackfillOutcome> {
  // Notify once even when recovery needs several pages. A later failure
  // still delivers the rows already fetched to a live owner.
  const fetched: TurnRow[] = [];
  try {
    return await walkPages(req, fetched);
  } finally {
    if (fetched.length > 0 && req.stillCurrent()) req.onPage(fetched);
  }
}

async function walkPages(req: BackfillRequest, fetched: TurnRow[]): Promise<BackfillOutcome> {
  const { anchorMs, stillCurrent, workspaceId, fleetId } = req;
  const floorMs = anchorMs === null ? null : Math.max(anchorMs - BACKFILL_OVERLAP_MS, 0);
  const messages = steerMessagesUrl(workspaceId, fleetId);
  let watermark = req.watermarkMs === undefined ? anchorMs : req.watermarkMs;
  let cursor: string | undefined;
  // The walk ends when the server reports no next page or the anchor is
  // reached; a cursor it already followed would replay forever, so that fails
  // the window and the next reconnect retries it.
  const followed = new Set<string>();

  for (;;) {
    const url = cursor === undefined ? messages : `${messages}?${new URLSearchParams({starting_after: cursor})}`;
    const body = await fetchBackfillPage(url, req);
    if ("ok" in body) return body;
    if (!stillCurrent()) return { ok: false };

    watermark = maxServerCreatedAt(watermark, body.items);
    fetched.push(...(floorMs === null ? body.items : body.items.filter(row => Date.parse(row.created_at) >= floorMs)));

    const oldest = oldestCreatedAt(body.items);
    if (floorMs === null && body.next_cursor) return {ok: true, watermark, continuation: body.next_cursor};
    if (!body.next_cursor || floorMs === null || oldest === null || oldest < floorMs) {
      return { ok: true, watermark };
    }
    if (followed.has(body.next_cursor)) {
      warnBackfillFailure(`recovery repeated page cursor ${body.next_cursor}`);
      return {ok: false, permanent: true};
    }
    followed.add(body.next_cursor);
    cursor = body.next_cursor;
  }
}

type EntryWalk = Pick<BackfillRequest, "stillCurrent" | "onPage"> & {
  /** Runs inside the same coalesced recovery, including an empty/failed list. */
  onComplete: (stillCurrent: () => boolean, signal: AbortSignal) => Promise<void>;
};

/**
 * The gap-recovery walk for one registry entry — after a reconnect, or when
 * the daemon says frames were lost. The watermark advances only on a
 * completed (or explicitly-truncated) walk; a failure leaves it at the anchor
 * so the next recovery retries the same window. Merges are id-deduped, so the
 * retry is idempotent.
 *
 * One walk at a time per entry. A recovery asked for during a walk may cover
 * frames lost after that walk read its window, so it queues one more walk to
 * run from the advanced watermark when this one ends; any number of requests
 * meanwhile share that one.
 */
export async function backfillEntry(entry: Entry, fleetId: string, walk: EntryWalk, attempt = 0): Promise<void> {
  cancelPendingReconnect(entry.backfillRetry);
  if (entry.backfillInFlight) {
    entry.backfillQueued = true;
    return;
  }
  const controller = new AbortController();
  const stillCurrent = () => !controller.signal.aborted && walk.stillCurrent();
  entry.backfillInFlight = controller;
  if (entry.snapshot.historyRecovery === "failed") patchSnapshot(entry, {historyRecovery: "retrying"});
  try {
    let result: BackfillOutcome;
    do {
      result = await walkEntry(entry, fleetId, {...walk, stillCurrent}, controller.signal);
    } while (entry.backfillQueued && stillCurrent());
    if (!stillCurrent()) return;
    if (result.ok) {
      if (entry.snapshot.historyRecovery !== null) patchSnapshot(entry, {historyRecovery: null});
    } else if (result.permanent) {
      patchSnapshot(entry, {historyRecovery: "failed"});
    } else {
      // The stream's own retry policy, which never gives up: past the fast
      // attempts the person is told messages may be missing while it goes on.
      // A new gap or reconnect takes over this timer and starts immediately
      // from the same watermark.
      if (attempt >= FAST_RECONNECT_ATTEMPTS && entry.snapshot.historyRecovery === null) patchSnapshot(entry, {historyRecovery: "retrying"});
      entry.backfillRetry.reconnectTimer = setTimeout(() => {
        void backfillEntry(entry, fleetId, walk, attempt + 1);
      }, retryDelayMs(attempt + 1));
    }
  } finally {
    if (entry.backfillInFlight === controller) entry.backfillInFlight = null;
  }
}

export function cancelBackfill(entry: Entry): void {
  cancelPendingReconnect(entry.backfillRetry);
  entry.backfillInFlight?.abort();
  entry.backfillInFlight = null;
}

async function walkEntry(entry: Entry, fleetId: string, walk: EntryWalk, signal: AbortSignal): Promise<BackfillOutcome> {
  entry.backfillQueued = false;
  try {
    const outcome = await runBackfill({
      workspaceId: entry.workspaceId,
      fleetId,
      anchorMs: recoveryAnchorMs(entry),
      watermarkMs: entry.serverSinceMs,
      signal,
      ...walk,
    });
    if (outcome.ok && walk.stillCurrent()) {
      entry.serverSinceMs = outcome.watermark;
      if (outcome.continuation) patchSnapshot(entry, {recoveredCursor: outcome.continuation});
    }
    return outcome;
  } catch (err) {
    if (walk.stillCurrent()) warnBackfillFailure(err);
    return {ok: false};
  } finally {
    if (walk.stillCurrent()) await walk.onComplete(walk.stillCurrent, signal);
  }
}

// A waiting row's history row carries its intake time, so a message held
// during an outage lands below the watermark when it waited longer than the
// overlap. The walk reaches back to the oldest message this thread still shows
// as waiting; the watermark itself never moves back for it.
function recoveryAnchorMs(entry: Entry): number | null {
  let anchor = entry.serverSinceMs;
  if (anchor === null) return null;
  for (const turn of entry.snapshot.turns) {
    if (turn.status === AGENTSFLEET_TURN_STATUS.QUEUED) {
      anchor = Math.min(anchor, turn.createdAt.getTime());
    }
  }
  return anchor;
}
