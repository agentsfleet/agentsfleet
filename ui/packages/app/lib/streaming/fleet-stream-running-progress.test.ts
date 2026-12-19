import { afterEach, describe, expect, it, vi } from "vitest";
import { createEntry } from "./fleet-stream-entry";
import { recoverGap, type LiveEntry } from "./fleet-stream-dispatch";
import { disposeReplyStreams, recoverRunningReplies, setTurnDetailReader, watchReply, type TurnDetailReader } from "./fleet-stream-reply-registry";
import { getSnapshot, subscribe } from "@/tests/helpers/fleet-streams";
import { flushBackfill, pageWith } from "@/tests/helpers/fleet-stream-backfill-fixtures";
import { FRAME_KIND } from "@/lib/api/turns-types";
import { row, WS, Z_A, setupRegistryTests, sourceAt } from "@/tests/helpers/fleet-stream-registry-fixtures";
import type { DurableTaskActivityHistory } from "../task-activity";

const TURN = "running-progress";
const progress: DurableTaskActivityHistory = {items: [{kind: "durable_task_transfer_progress", progress: {
  activity_id: "019f0000-0000-7000-8000-000000000001", durable_task_id: null, source_turn_id: null,
  operation: "capture", phase: "uploading", provider: null, model: null, completed: 3, total: 10,
}}]};

function entry(): LiveEntry {
  const current = createEntry(WS, [row({turn_id: TURN, status: "received"})]);
  return Object.assign(current, {isCurrent: () => true,
    apply: (update: Parameters<LiveEntry["apply"]>[0]) => { current.snapshot.turns = update(current.snapshot.turns); }});
}

afterEach(() => { setTurnDetailReader(null); vi.unstubAllGlobals(); });

describe("running detail authorization", () => {
  setupRegistryTests();
  it("cancels the first read on revocation, ignores its late reply and never starts the next read", async () => {
    const response = Promise.withResolvers<Awaited<ReturnType<TurnDetailReader>>>();
    const read = vi.fn<TurnDetailReader>().mockReturnValue(response.promise);
    setTurnDetailReader(read);
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(pageWith([])));
    const rows = [TURN, "next"].map(turn_id => row({turn_id, status: "received", response_text: null}));
    const release = subscribe(WS, Z_A, rows, () => {});
    const source = sourceAt(0);
    source.open();
    source.heartbeat();
    source.emit({kind: FRAME_KIND.CATCHING_UP, dropped: 1});
    await flushBackfill();
    expect(read).toHaveBeenCalledTimes(1);
    const turn_id = read.mock.calls[0]?.[2];
    const before = getSnapshot(Z_A).turns;
    source.revokeAccess();
    response.resolve({ok: true, data: row({turn_id, status: "processed", response_text: "late reply"})});
    await flushBackfill();
    expect(getSnapshot(Z_A).turns).toBe(before);
    expect(read).toHaveBeenCalledTimes(1);
    expect(read.mock.calls[0]?.[3]?.aborted).toBe(true);
    release();
  });
});

describe("running progress readback", () => {
  it("recovers a turn older than an empty gap list while live traffic continues", async () => {
    const current = entry();
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue({ok: true, json: async () => ({items: [], next_cursor: null})}));
    const read = vi.fn<TurnDetailReader>().mockResolvedValue({ok: true,
      data: row({turn_id: TURN, status: "received", durable_task_activity: progress})});
    setTurnDetailReader(read);
    current.replyHeard.set(TURN, Date.now());
    recoverGap(current, Z_A);
    await vi.waitFor(() => expect(current.backfillInFlight).toBeNull());
    expect(read).toHaveBeenCalledExactlyOnceWith(WS, Z_A, TURN, expect.any(AbortSignal));
    expect(current.snapshot.turns[0]?.durableTaskActivity).toEqual(progress);
    expect(current.snapshot.turns[0]?.status).toBe("received");
  });

  it("waits for an older in-flight read before recovering a newer gap", async () => {
    const current = entry();
    let answer!: (result: Awaited<ReturnType<TurnDetailReader>>) => void;
    const read = vi.fn<TurnDetailReader>()
      .mockReturnValueOnce(new Promise(resolve => { answer = resolve; }))
      .mockResolvedValue({ok: true, data: row({turn_id: TURN, status: "received", durable_task_activity: progress})});
    setTurnDetailReader(read);
    watchReply(current, Z_A, TURN, current.apply, current.isCurrent, true);
    watchReply(current, Z_A, TURN, current.apply, current.isCurrent, true);
    const recovery = recoverRunningReplies(current, Z_A, current.apply, current.isCurrent, new AbortController().signal);
    expect(read).toHaveBeenCalledTimes(1);
    answer({ok: true, data: row({turn_id: TURN, status: "received"})});
    await recovery;
    expect(read).toHaveBeenCalledTimes(2);
    expect(current.snapshot.turns[0]?.durableTaskActivity).toEqual(progress);
    expect(current.runningReads.size).toBe(0);
  });

  it("drops a previously started silence read when revocation clears its watch during a gap", async () => {
    const current = entry();
    const response = Promise.withResolvers<Awaited<ReturnType<TurnDetailReader>>>();
    const read = vi.fn<TurnDetailReader>().mockReturnValue(response.promise);
    setTurnDetailReader(read);
    watchReply(current, Z_A, TURN, current.apply, current.isCurrent, true);
    const owner = new AbortController();
    const recovery = recoverRunningReplies(current, Z_A, current.apply, () => !owner.signal.aborted, owner.signal);
    owner.abort();
    disposeReplyStreams(current);
    response.resolve({ok: true, data: row({turn_id: TURN, status: "processed", response_text: "expired"})});
    await recovery;
    expect(read).toHaveBeenCalledTimes(1);
    expect(current.snapshot.turns[0]?.status).toBe("received");
  });

  it("rechecks ownership after waiting for an older detail read", async () => {
    const current = entry();
    let answer!: (result: Awaited<ReturnType<TurnDetailReader>>) => void;
    const read = vi.fn<TurnDetailReader>().mockReturnValue(new Promise(resolve => { answer = resolve; }));
    setTurnDetailReader(read);
    let owned = true;
    const isCurrent = () => owned;
    watchReply(current, Z_A, TURN, current.apply, isCurrent, true);
    const recovery = recoverRunningReplies(current, Z_A, current.apply, isCurrent, new AbortController().signal);
    owned = false;
    answer({ok: true, data: row({turn_id: TURN, status: "received", durable_task_activity: progress})});
    await recovery;
    expect(read).toHaveBeenCalledTimes(1);
    expect(current.snapshot.turns[0]?.durableTaskActivity).toBeUndefined();
    expect(current.runningReads.size).toBe(0);
  });

  it("does not read or write for an entry whose subscriber is gone", async () => {
    const current = entry();
    const read = vi.fn<TurnDetailReader>();
    setTurnDetailReader(read);
    await recoverRunningReplies(current, Z_A, current.apply, () => false, new AbortController().signal);
    expect(read).not.toHaveBeenCalled();
    expect(current.snapshot.turns[0]?.durableTaskActivity).toBeUndefined();
  });
});
