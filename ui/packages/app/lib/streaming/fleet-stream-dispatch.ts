import { type LiveFrame } from "@/lib/api/turns";
import { z } from "zod";
import { FRAME_KIND } from "@/lib/api/turns-types";
import { backfillEntry } from "./fleet-stream-backfill";
import type { Entry } from "./fleet-stream-entry";
import { factsOf } from "./fleet-stream-facts";
import { applyLiveFrame, mergeBackfill } from "./fleet-stream-frames";
import { markUnconfirmedActivity } from "./fleet-stream-context";
import {
  dispatchReplyFrame,
  markReplyGap,
  recoverRunningReplies,
  settleRepliesFromBackfill,
  watchRunningRows,
  type ApplyTurns,
} from "./fleet-stream-reply-registry";
import { acceptAttemptFrame } from "./fleet-stream-attempt";
import { patchSnapshot, patchGateFacts, setTurns } from "./fleet-stream-snapshot";

// Where a live frame goes: held while a send here awaits its 202
// (`HeldTurns`), else onto the thread. The registry owns the entry and the
// EventSource; this owns what a frame does to the entry.

// An entry the registry holds, with the write every reply helper makes and its
// check that this entry still owns the fleet. Both are made once, when the
// entry is adopted, so a frame allocates neither.
export type LiveEntry = Entry & { apply: ApplyTurns; isCurrent: () => boolean };

const DurableTaskChange = z.object({durable_task_id: z.uuidv7(), resource_version: z.number().int().positive().max(Number.MAX_SAFE_INTEGER)});

// Reads back what the stream missed. A burst of gap signals during a walk
// costs one more walk after it, not one each.
export function recoverGap(entry: LiveEntry, fleetId: string): void {
  delete entry.lastTaskHint;
  patchSnapshot(entry, {durableTasksSeq: entry.snapshot.durableTasksSeq + 1, approvalsSeq: entry.snapshot.approvalsSeq + 1});
  setTurns(entry, markUnconfirmedActivity);
  void backfillEntry(entry, fleetId, {
    stillCurrent: entry.isCurrent,
    onComplete: (current, signal) => recoverRunningReplies(entry, fleetId, entry.apply, current, signal),
    onPage: (rows) => {
      // A held turn the page settles lands its live frames first. The durable
      // row then settles it with the saved reply and trace.
      landFrames(entry, fleetId, entry.held.releaseTurns(new Set(rows.map((row) => row.turn_id))));
      setTurns(entry, (prev) => mergeBackfill(prev, rows));
      watchRunningRows(entry, rows);
      settleRepliesFromBackfill(entry, fleetId, rows, entry.apply, entry.isCurrent);
    },
  });
}

export function onFrame(entry: LiveEntry, fleetId: string, frame: LiveFrame): void {
  // Only the row waits on a send receipt or decoder. The fleet status and
  // approval count must land in wire order, even if history settles the row.
  if (frame.kind === FRAME_KIND.TURN_COMPLETE && (entry.held.has(frame.turn_id) || entry.replyStreams.has(frame.turn_id))) {
    entry.apply(prev => prev, factsOf(frame));
    frame = {...frame, fleet_status: undefined, pending_approvals: undefined};
  }
  if (entry.held.take(frame, entry.snapshot.turns)) return;
  applyFrame(entry, fleetId, frame);
}

/** Frames a hold let go of, onto the thread in the order they arrived. */
export function landFrames(entry: LiveEntry, fleetId: string, frames: readonly LiveFrame[]): void {
  for (const frame of frames) applyFrame(entry, fleetId, frame);
}

function applyFrame(entry: LiveEntry, fleetId: string, frame: LiveFrame): void {
  if (frame.kind === FRAME_KIND.DURABLE_TASK_CHANGED) {
    const hint = DurableTaskChange.safeParse(frame).data;
    if (!hint) return;
    const previous = entry.lastTaskHint;
    if (hint.durable_task_id === previous?.durable_task_id && hint.resource_version === previous.resource_version) return;
    entry.lastTaskHint = hint;
    patchSnapshot(entry, {durableTasksSeq: entry.snapshot.durableTasksSeq + 1});
    return;
  }
  // The first HTTP read can precede subscription. A ready stream closes that
  // gap even when the task's only hint was published before we subscribed.
  if (frame.kind === FRAME_KIND.HELLO) {
    delete entry.lastTaskHint;
    patchSnapshot(entry, {durableTasksSeq: entry.snapshot.durableTasksSeq + 1, approvalsSeq: entry.snapshot.approvalsSeq + 1});
    return;
  }
  // The daemon lost frames for this stream — dropped behind a slow reader, or
  // a subscription lost and re-established — so read them back as a reconnect does.
  if (frame.kind === FRAME_KIND.CATCHING_UP) {
    markReplyGap(entry);
    recoverGap(entry, fleetId);
    return;
  }
  if (!acceptAttemptFrame(entry, frame, entry.apply)) return;
  if (dispatchReplyFrame(entry, fleetId, frame, entry.apply, entry.isCurrent)) return;
  // A completion carries the fleet's status and pending count beside its row;
  // a gate frame carries the count alone and touches no row.
  const facts = factsOf(frame);
  if (frame.kind === FRAME_KIND.GATE_OPENED || frame.kind === FRAME_KIND.GATE_RESOLVED) {
    patchGateFacts(entry, facts);
    return;
  }
  setTurns(entry, (prev) => applyLiveFrame(prev, frame), facts);
}
