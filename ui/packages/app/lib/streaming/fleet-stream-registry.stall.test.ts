import { beforeEach, describe, expect, it, vi } from "vitest";
import { FRAME_KIND } from "@/lib/api/turns-types";
import { OUTCOME } from "@/lib/turns/turn-summary";
import { appendOptimistic, getSnapshot, reconcileOptimistic, reconcileServerRows, subscribe } from "@/tests/helpers/fleet-streams";
import { REPLY_STALL_MS, setTurnDetailReader, type TurnDetailReader } from "./fleet-stream-reply-registry";
import { AGENTSFLEET_TURN_STATUS } from "./fleet-stream-row";
import { IDLE_RELEASE_MS, setupRegistryTests, row, sourceAt, WS, Z_A } from "@/tests/helpers/fleet-stream-registry-fixtures";
import { failedAction, fleetActionsMock, getFleetTurnActionMock, resetFleetTurnAction } from "@/tests/helpers/fleet-stream-reply-action-mock";

// Every running turn's row reaches an ending the operator can see, even when
// the frame that would have ended it never arrives.

// Every write to any entry's rows, counted: a torn-down entry has no listener
// left to notice one, so this is the only witness to a stale write.
const rowWrites = vi.hoisted(() => ({ count: 0 }));
vi.mock("./fleet-stream-snapshot", async (importActual) => {
  const actual = await importActual<typeof import("./fleet-stream-snapshot")>();
  return {
    ...actual,
    setTurns: (...args: Parameters<typeof actual.setTurns>) => {
      rowWrites.count += 1;
      actual.setTurns(...args);
    },
  };
});

const { AGENT_ERROR, PROCESSED, RECEIVED } = AGENTSFLEET_TURN_STATUS;
const RAN = "evt_ran";
const THINKING = "evt_thinking";
const LATE = "evt_late";
const DEPLOYED = "Deployed.";
const DONE = "Done.";
const DEPLOY_TOOL = "deploy";
const ACTOR = "steer:pending";
const MESSAGE = "deploy";
// The server's keepalive cadence while nothing else is said.
const KEEPALIVE_MS = 15_000;
const SAVED = {
  ok: true,
  data: row({ turn_id: RAN, actor: ACTOR, status: PROCESSED, request_json: JSON.stringify({ message: MESSAGE }), response_text: DEPLOYED }),
};
const UNAVAILABLE = { ok: false, error: "unavailable", status: 503 };
const NOT_FOUND = { ok: false, error: "not found", status: 404 };
const GONE = { ok: false, error: "gone", status: 410 };

setupRegistryTests();
beforeEach(() => {
  resetFleetTurnAction();
  setTurnDetailReader(fleetActionsMock().getFleetTurnAction as TurnDetailReader);
});

function shown(turnId: string) {
  return getSnapshot(Z_A).turns.find((turn) => turn.id === turnId);
}

// A send answered as a replay of a turn this page never held.
function replayed(turnId: string): void {
  const tempId = appendOptimistic(Z_A, MESSAGE, ACTOR);
  reconcileOptimistic(Z_A, tempId, turnId, true);
}

// The stream stays up for `ms`, saying nothing but keepalives.
async function keepaliveFor(ms: number): Promise<void> {
  for (let passed = 0; passed < ms; passed += KEEPALIVE_MS) {
    await vi.advanceTimersByTimeAsync(KEEPALIVE_MS);
    sourceAt(0).heartbeat();
  }
  await vi.advanceTimersByTimeAsync(0);
}

describe("a replayed send", () => {
  it("test_replayed_answer_settles_from_detail", async () => {
    getFleetTurnActionMock.mockResolvedValueOnce(SAVED);
    const release = subscribe(WS, Z_A, [], () => {});
    replayed(RAN);
    await vi.advanceTimersByTimeAsync(0);
    expect(getFleetTurnActionMock).toHaveBeenCalledExactlyOnceWith(WS, Z_A, RAN, expect.any(AbortSignal));
    expect(getSnapshot(Z_A).turns).toHaveLength(1);
    expect(shown(RAN)).toMatchObject({ status: PROCESSED, reply: DEPLOYED, text: MESSAGE });
    // Settled, so the sweep reads nothing more.
    await keepaliveFor(REPLY_STALL_MS);
    expect(getFleetTurnActionMock).toHaveBeenCalledTimes(1);
    release();
  });

  it("keeps its row when the read fails, and the stall read retries it once", async () => {
    getFleetTurnActionMock.mockResolvedValueOnce(UNAVAILABLE).mockResolvedValueOnce(SAVED);
    const release = subscribe(WS, Z_A, [], () => {});
    replayed(RAN);
    await vi.advanceTimersByTimeAsync(0);
    expect(shown(RAN)?.status).toBe(RECEIVED);

    await keepaliveFor(REPLY_STALL_MS);
    expect(getFleetTurnActionMock).toHaveBeenCalledTimes(2);
    expect(shown(RAN)?.status).toBe(PROCESSED);
    release();
  });

  it("test_replayed_answer_settles_from_detail: a first read of 404 is a turn still queued, and its row waits for it", async () => {
    getFleetTurnActionMock.mockResolvedValueOnce(NOT_FOUND).mockResolvedValueOnce(SAVED);
    const release = subscribe(WS, Z_A, [], () => {});
    replayed(RAN);
    await vi.advanceTimersByTimeAsync(0);
    // No runner has written its row yet: nothing settles it as gone.
    expect(shown(RAN)).toMatchObject({ status: RECEIVED, clientTimestamp: true });
    expect(shown(RAN)?.outcome).not.toBe(OUTCOME.REPLY_GONE);
    // Read again one silence window later, and settled by the row once it exists.
    await keepaliveFor(REPLY_STALL_MS);
    expect(getFleetTurnActionMock).toHaveBeenCalledTimes(2);
    expect(shown(RAN)).toMatchObject({ status: PROCESSED, reply: DEPLOYED });
    release();
  });

  it("a queued replay whose first read was 404 still settles from its frames", async () => {
    getFleetTurnActionMock.mockResolvedValue(NOT_FOUND);
    const release = subscribe(WS, Z_A, [], () => {});
    replayed(RAN);
    await vi.advanceTimersByTimeAsync(0);
    sourceAt(0).emit({ kind: FRAME_KIND.TURN_RECEIVED, turn_id: RAN, actor: ACTOR });
    sourceAt(0).emit({ kind: FRAME_KIND.TURN_COMPLETE, turn_id: RAN, status: PROCESSED, final_reply: DEPLOYED });
    await vi.advanceTimersByTimeAsync(0);
    expect(shown(RAN)).toMatchObject({ status: PROCESSED, reply: DEPLOYED });
    await keepaliveFor(REPLY_STALL_MS);
    expect(getFleetTurnActionMock).toHaveBeenCalledTimes(1);
    release();
  });

  it.each(["before", "after"])("keeps an admitted send when a queued 404 arrives %s the runner starts", async order => {
    const pending = Promise.withResolvers<typeof NOT_FOUND>();
    getFleetTurnActionMock.mockReturnValueOnce(pending.promise);
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    const temp = appendOptimistic(Z_A, MESSAGE, ACTOR);
    reconcileOptimistic(Z_A, temp, RAN, false);
    source.emit({kind: FRAME_KIND.TURN_ADMITTED, turn_id: RAN, actor: ACTOR, message: MESSAGE});
    await keepaliveFor(REPLY_STALL_MS);
    expect(getFleetTurnActionMock).toHaveBeenCalledTimes(1);
    const start = () => source.emit({kind: FRAME_KIND.TURN_RECEIVED, turn_id: RAN, actor: ACTOR});
    if (order === "after") start();
    pending.resolve(NOT_FOUND);
    await vi.advanceTimersByTimeAsync(0);
    expect(shown(RAN)?.status).toBe(RECEIVED);
    if (order === "before") start();
    source.emit({kind: FRAME_KIND.CHUNK, turn_id: RAN, text: DONE, text_kind: "answer", stream_start: true, stream_contiguous: true, stream_seq: 0});
    await vi.waitFor(() => expect(shown(RAN)?.reply).toBe(DONE));
    release();
  });

  it("a turn a read once found running, then 404, settles as gone", async () => {
    getFleetTurnActionMock
      .mockResolvedValueOnce({ ok: true, data: row({ turn_id: RAN, actor: ACTOR, status: RECEIVED, response_text: null }) })
      .mockResolvedValueOnce(NOT_FOUND);
    const release = subscribe(WS, Z_A, [], () => {});
    replayed(RAN);
    await keepaliveFor(REPLY_STALL_MS);
    expect(shown(RAN)).toMatchObject({ status: AGENT_ERROR, outcome: OUTCOME.REPLY_GONE });
    release();
  });

  it("keeps its row when the read throws", async () => {
    failedAction.enabled = true;
    const release = subscribe(WS, Z_A, [], () => {});
    replayed(RAN);
    await vi.advanceTimersByTimeAsync(0);
    expect(failedAction.calls).toBe(1);
    expect(shown(RAN)?.status).toBe(RECEIVED);
    release();
  });

  it("waits for frames when its turn is loaded and still running", async () => {
    const release = subscribe(WS, Z_A, [], () => {});
    sourceAt(0).emit({ kind: FRAME_KIND.TURN_RECEIVED, turn_id: RAN, actor: ACTOR });
    replayed(RAN);
    await vi.advanceTimersByTimeAsync(0);
    expect(getFleetTurnActionMock).not.toHaveBeenCalled();
    release();
  });

  it("test_replayed_answer_settles_from_detail: reads nothing for a replay whose settled turn the page already holds", async () => {
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    source.emit({ kind: FRAME_KIND.TURN_RECEIVED, turn_id: RAN, actor: ACTOR });
    source.emit({ kind: FRAME_KIND.TURN_COMPLETE, turn_id: RAN, status: PROCESSED, final_reply: DEPLOYED });
    await vi.advanceTimersByTimeAsync(0);
    const settled = shown(RAN);
    expect(settled).toMatchObject({ status: PROCESSED, reply: DEPLOYED });

    replayed(RAN);
    // Neither at once nor after a silence: the row it holds is already final.
    await keepaliveFor(REPLY_STALL_MS);
    expect(getFleetTurnActionMock).not.toHaveBeenCalled();
    expect(getSnapshot(Z_A).turns).toHaveLength(1);
    expect(shown(RAN)).toMatchObject({ status: PROCESSED, reply: DEPLOYED, outcome: settled?.outcome });
    release();
  });

  it("reads nothing without a reader", async () => {
    setTurnDetailReader(null);
    const release = subscribe(WS, Z_A, [], () => {});
    replayed(RAN);
    await keepaliveFor(REPLY_STALL_MS * 2);
    expect(shown(RAN)?.status).toBe(RECEIVED);
    expect(getFleetTurnActionMock).not.toHaveBeenCalled();
    release();
  });

  it("writes nothing from a read that answers after its fleet was torn down", async () => {
    let answer: (value: unknown) => void = () => undefined;
    getFleetTurnActionMock.mockReturnValueOnce(new Promise((resolve) => (answer = resolve)));
    const release = subscribe(WS, Z_A, [], () => {});
    replayed(LATE);
    expect(getFleetTurnActionMock).toHaveBeenCalledExactlyOnceWith(WS, Z_A, LATE, expect.any(AbortSignal));
    // The send's own writes prove the witness counts.
    expect(rowWrites.count).toBeGreaterThan(0);

    release();
    await vi.advanceTimersByTimeAsync(IDLE_RELEASE_MS);
    expect(getSnapshot(Z_A).turns).toHaveLength(0);

    expect(getFleetTurnActionMock).toHaveBeenCalledWith(WS, Z_A, LATE, expect.objectContaining({aborted: true}));
    rowWrites.count = 0;
    answer({ ok: true, data: row({ turn_id: LATE, actor: ACTOR, status: PROCESSED, response_text: "Too late." }) });
    await vi.advanceTimersByTimeAsync(0);
    expect(rowWrites.count).toBe(0);
  });
});

describe("a running reply that stops hearing frames", () => {
  it("ignores fleet-wide traffic without a turn id when watching for stalled replies", async () => {
    const release = subscribe(WS, Z_A, [], () => {});
    sourceAt(0).emitRaw(JSON.stringify({kind: "fleet.notice"}));
    await keepaliveFor(REPLY_STALL_MS);
    expect(getFleetTurnActionMock).not.toHaveBeenCalled();
    release();
  });

  it("test_lost_completion_stops_the_thought_clock", async () => {
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    source.emit({ kind: FRAME_KIND.TURN_RECEIVED, turn_id: THINKING, actor: ACTOR });
    source.emit({ kind: FRAME_KIND.CHUNK, turn_id: THINKING, text: "Checking", text_kind: "reasoning", stream_start: true, stream_contiguous: true, stream_seq: 0 });
    await vi.advanceTimersByTimeAsync(0);
    expect(shown(THINKING)?.thinking).toBe(true);
    expect(shown(THINKING)?.reasoningEndedAtMs).toBeUndefined();

    // The completion never arrives; the stream stays up.
    getFleetTurnActionMock.mockResolvedValueOnce({ ok: true, data: row({ turn_id: THINKING, status: PROCESSED, response_text: DONE }) });
    await keepaliveFor(REPLY_STALL_MS);
    const settled = shown(THINKING);
    expect(settled).toMatchObject({ status: PROCESSED, thinking: false, reply: DONE });
    expect(settled?.reasoningEndedAtMs).toBeGreaterThanOrEqual(settled?.reasoningStartedAtMs ?? Infinity);
    release();
  });

  it("is heard again on every frame, and read once per silence window while it runs", async () => {
    getFleetTurnActionMock.mockResolvedValue({ ok: true, data: row({ turn_id: THINKING, status: RECEIVED, response_text: null }) });
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    source.emit({ kind: FRAME_KIND.TURN_RECEIVED, turn_id: THINKING, actor: ACTOR });
    await keepaliveFor(REPLY_STALL_MS - KEEPALIVE_MS);
    source.emit({ call_id: DEPLOY_TOOL, kind: FRAME_KIND.TOOL_CALL_PROGRESS, turn_id: THINKING, name: DEPLOY_TOOL, elapsed_ms: 1 });
    await keepaliveFor(REPLY_STALL_MS - KEEPALIVE_MS);
    expect(getFleetTurnActionMock).not.toHaveBeenCalled();

    // Still running each time it is read, so it is read again one window
    // later: three windows of silence, three reads, never a tight loop.
    await keepaliveFor(REPLY_STALL_MS * 3);
    expect(getFleetTurnActionMock).toHaveBeenCalledTimes(3);
    expect(shown(THINKING)?.status).toBe(RECEIVED);
    release();
  });

  it("test_stall_read_retries_each_silence_window: reads a lost completion again after a failed read, one silence window later", async () => {
    getFleetTurnActionMock
      .mockResolvedValueOnce(UNAVAILABLE)
      .mockResolvedValueOnce({ ok: true, data: row({ turn_id: THINKING, status: PROCESSED, response_text: DONE }) });
    const release = subscribe(WS, Z_A, [], () => {});
    sourceAt(0).emit({ kind: FRAME_KIND.TURN_RECEIVED, turn_id: THINKING, actor: ACTOR });

    await keepaliveFor(REPLY_STALL_MS);
    expect(getFleetTurnActionMock).toHaveBeenCalledTimes(1);
    expect(shown(THINKING)?.status).toBe(RECEIVED);

    await keepaliveFor(REPLY_STALL_MS);
    expect(getFleetTurnActionMock).toHaveBeenCalledTimes(2);
    expect(shown(THINKING)).toMatchObject({ status: PROCESSED, reply: DONE });

    // Settled, so the watch is gone.
    await keepaliveFor(REPLY_STALL_MS);
    expect(getFleetTurnActionMock).toHaveBeenCalledTimes(2);
    release();
  });

  it.each([NOT_FOUND, GONE])("test_stall_read_retries_each_silence_window: stops reading a turn its read found gone ($status), and settles its row", async (gone) => {
    getFleetTurnActionMock.mockResolvedValue(gone);
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    source.emit({ kind: FRAME_KIND.TURN_RECEIVED, turn_id: THINKING, actor: ACTOR });
    source.emit({ kind: FRAME_KIND.CHUNK, turn_id: THINKING, text: "Checking", text_kind: "reasoning", stream_start: true, stream_contiguous: true, stream_seq: 0 });
    // Final: three windows of silence, one read.
    await keepaliveFor(REPLY_STALL_MS * 3);
    expect(getFleetTurnActionMock).toHaveBeenCalledExactlyOnceWith(WS, Z_A, THINKING, expect.any(AbortSignal));
    // Nothing is left to wait for: the wait and the Thought clock both end.
    const settled = shown(THINKING);
    expect(settled).toMatchObject({ status: AGENT_ERROR, reply: "", thinking: false, replyRecovering: false, outcome: OUTCOME.REPLY_GONE });
    expect(settled?.reasoningEndedAtMs).toBeDefined();
    release();
  });

  it("test_frame_ending_silence_reads_nothing: does not read the turn whose frame ends a long silence", async () => {
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    source.emit({ kind: FRAME_KIND.TURN_RECEIVED, turn_id: THINKING, actor: ACTOR });
    // The stream stays up without a word about this turn for a whole window,
    // and the next thing it says is about this turn.
    await vi.advanceTimersByTimeAsync(KEEPALIVE_MS);
    source.heartbeat();
    await vi.advanceTimersByTimeAsync(KEEPALIVE_MS);
    source.heartbeat();
    await vi.advanceTimersByTimeAsync(KEEPALIVE_MS);
    source.emit({ call_id: DEPLOY_TOOL, kind: FRAME_KIND.TOOL_CALL_PROGRESS, turn_id: THINKING, name: DEPLOY_TOOL, elapsed_ms: 1 });
    await vi.advanceTimersByTimeAsync(0);
    expect(getFleetTurnActionMock).not.toHaveBeenCalled();
    release();
  });

  it("forgets a turn its completion frame ended", async () => {
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    source.emit({ kind: FRAME_KIND.TURN_RECEIVED, turn_id: THINKING, actor: ACTOR });
    source.emit({ kind: FRAME_KIND.TURN_COMPLETE, turn_id: THINKING, status: PROCESSED, final_reply: DONE });
    await keepaliveFor(REPLY_STALL_MS);
    expect(getFleetTurnActionMock).not.toHaveBeenCalled();
    release();
  });
});

// The first open reads no backfill, so a completion published between the
// server render and the subscribe reaches this tab only through a read.
describe("a row the server render shows running", () => {
  const RUNNING = row({ turn_id: THINKING, actor: ACTOR, status: RECEIVED, response_text: null });
  const ENDED = { ok: true, data: row({ turn_id: THINKING, actor: ACTOR, status: PROCESSED, response_text: DONE }) };

  it("test_initial_running_row_settles_after_the_stall_window", async () => {
    getFleetTurnActionMock.mockResolvedValueOnce(ENDED);
    const release = subscribe(WS, Z_A, [RUNNING], () => {});
    sourceAt(0).open();
    // No frame about it ever arrives; nothing is read before the window ends.
    await keepaliveFor(REPLY_STALL_MS - KEEPALIVE_MS);
    expect(getFleetTurnActionMock).not.toHaveBeenCalled();

    await keepaliveFor(KEEPALIVE_MS);
    expect(getFleetTurnActionMock).toHaveBeenCalledExactlyOnceWith(WS, Z_A, THINKING, expect.any(AbortSignal));
    expect(shown(THINKING)).toMatchObject({ status: PROCESSED, reply: DONE });
    release();
  });

  it("watches a running row a later server render brings in, and keeps an earlier row's stamp", async () => {
    getFleetTurnActionMock.mockResolvedValue(ENDED);
    const release = subscribe(WS, Z_A, [RUNNING], () => {});
    await keepaliveFor(REPLY_STALL_MS - KEEPALIVE_MS);
    // A re-render still shows it running: its stall read is not pushed back.
    reconcileServerRows(Z_A, [RUNNING, row({ turn_id: LATE, status: RECEIVED, response_text: null })]);
    await keepaliveFor(KEEPALIVE_MS);
    expect(getFleetTurnActionMock).toHaveBeenCalledExactlyOnceWith(WS, Z_A, THINKING, expect.any(AbortSignal));

    // The row the re-render brought in is read one window after it arrived.
    await keepaliveFor(REPLY_STALL_MS - KEEPALIVE_MS);
    expect(getFleetTurnActionMock).toHaveBeenLastCalledWith(WS, Z_A, LATE, expect.any(AbortSignal));
    release();
  });

  it("watches nothing for a server row already ended", async () => {
    const release = subscribe(WS, Z_A, [row({ turn_id: RAN, status: PROCESSED })], () => {});
    await keepaliveFor(REPLY_STALL_MS * 2);
    expect(getFleetTurnActionMock).not.toHaveBeenCalled();
    release();
  });
});
