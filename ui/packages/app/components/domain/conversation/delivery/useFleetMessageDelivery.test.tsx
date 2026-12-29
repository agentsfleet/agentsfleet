import { MessageNotSentError, type AppendMessage } from "@assistant-ui/react";
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { PENDING_SEND_STATE, type PendingSend, type PendingSendWriters } from "./useFleetPendingSends";
import { RETRIED_REQUEST, RETRIED_UPLOADS } from "@/lib/chat-message-text";
import { ERROR_CODE } from "@/lib/errors";
import { sendMarks } from "@/lib/streaming/send-marks";
import { sendsOut } from "@/lib/streaming/sends-out";
import { IN_ORDER, chunkOf, completionOf, markedSends } from "@/tests/helpers/send-marks-fixtures";

const postSteer = vi.hoisted(() => vi.fn());
const mint = vi.hoisted(() => ({ unavailable: false }));
vi.mock("@/lib/api/fleet-steer", () => ({ postSteer }));
vi.mock("@/lib/streaming/operation-id", async (importActual) => {
  const actual = await importActual<typeof import("@/lib/streaming/operation-id")>();
  return {
    ...actual,
    mintOperationId: () => {
      if (mint.unavailable) throw new actual.MintUnavailable();
      return actual.mintOperationId();
    },
  };
});

const { useMessageDelivery } = await import("./useFleetMessageDelivery");

const WORKSPACE = "ws_delivery";
const FLEET = "fleet_delivery";
const TURN_ID = "1790573387481-566";
const NO_ROW = "";
const OPTIMISTIC_ROW = "optim-1";
const DEPLOY = "deploy";
const STOP = "stop";
const ACCEPTED = { ok: true, data: { status: "accepted", turn_id: TURN_ID, replayed: false } };
const REPLAYED = { ok: true, data: { status: "accepted", turn_id: TURN_ID, replayed: true } };
const RUN_TURN_ID = "0190d5c2-7e1a-7000-8000-00000000e00f";
const FOLDED = { ok: true, data: { status: "accepted", turn_id: TURN_ID, replayed: false, disposition: "folded", folded_into_turn_id: RUN_TURN_ID } };
const OPERATION_CONFLICT = { ok: false, error: "conflict", status: 409, errorCode: ERROR_CODE.AGENTSFLEET_OPERATION_CONFLICT };
// Ten minutes: far longer than any send takes, to show that no clock ends it.
const LONG_MS = 600_000;
const never = () => new Promise<never>(() => undefined);

function message(text: string, custom: Record<string, unknown> = {}): AppendMessage {
  return {
    role: "user", content: [{ type: "text", text }], createdAt: new Date(0),
    metadata: { custom },
    parentId: null,
    sourceId: null,
    runConfig: undefined,
  };
}

function delivery(appendOptimistic: (text: string, actor: string) => string = () => OPTIMISTIC_ROW) {
  const writers: PendingSendWriters = {
    begin: vi.fn(),
    settle: vi.fn(),
    fail: vi.fn(),
    dismiss: vi.fn(),
    find: vi.fn(() => undefined),
    list: vi.fn(() => []),
  };
  const ctx = {
    workspaceId: WORKSPACE,
    fleetId: FLEET,
    fleetName: "release-watch",
    appendOptimistic,
    reconcileOptimistic: vi.fn(),
    discardOptimistic: vi.fn(),
    writers,
  };
  return { ctx, hook: renderHook(() => useMessageDelivery(ctx)) };
}

// The operation id and the signal of the `call`th steer, counted from one.
function sentId(call: number): string {
  return postSteer.mock.calls[call - 1]?.[3] as string;
}

it("keeps the original operation when the returned text is sent unchanged", async () => {
  postSteer.mockResolvedValueOnce({ok: false, error: "Connection dropped"}).mockResolvedValueOnce(ACCEPTED);
  const {hook} = delivery();
  await act(async () => {await expect(hook.result.current.onNew(message(DEPLOY))).rejects.toThrow();});
  await act(async () => {await hook.result.current.onNew(message(DEPLOY));});
  expect(sentId(2)).toBe(sentId(1));
});

function signalOf(call: number): AbortSignal {
  return postSteer.mock.calls[call - 1]?.[4] as AbortSignal;
}

// A ledger the delivery reads back: every entry it ended, in the state it
// ended, and gone from `find` once dismissed, as the real ledger's tombstone is.
function ledgerOf(writers: PendingSendWriters): void {
  const ended = new Map<string, PendingSend>();
  vi.mocked(writers.fail).mockImplementation((operationId, state) => {
    ended.set(operationId, { operationId, text: DEPLOY, state, submittedAtMs: 0 });
  });
  vi.mocked(writers.dismiss).mockImplementation((operationId) => {
    ended.set(operationId, { operationId, text: "", state: PENDING_SEND_STATE.DISMISSED, submittedAtMs: 0 });
  });
  vi.mocked(writers.find).mockImplementation((operationId) => {
    const entry = ended.get(operationId);
    return entry?.state === PENDING_SEND_STATE.DISMISSED ? undefined : entry;
  });
  vi.mocked(writers.list).mockImplementation(() => [...ended.values()]);
}

// The second steer went out, with its text, under an id of its own.
function expectSentAgainAsNew(text: string): void {
  expect(postSteer).toHaveBeenCalledTimes(2);
  expect(postSteer.mock.calls[1]?.[2]).toBe(text);
  expect(sentId(2)).toEqual(expect.any(String));
  expect(sentId(2)).not.toBe(sentId(1));
}

afterEach(() => {
  performance.clearMarks();
  sendMarks.reset();
  cleanup();
  vi.clearAllMocks();
  vi.useRealTimers();
  mint.unavailable = false;
});

describe("useMessageDelivery", () => {
  it("still sends and settles when the fleet's thread is gone", async () => {
    postSteer.mockResolvedValue(ACCEPTED);
    // The registry answers an empty id when the fleet's entry was released.
    const { ctx, hook } = delivery(() => NO_ROW);
    await act(() => hook.result.current.onNew(message(DEPLOY)));
    expect(postSteer).toHaveBeenCalledWith(WORKSPACE, FLEET, DEPLOY, expect.any(String), expect.any(AbortSignal));
    expect(ctx.writers.settle).toHaveBeenCalledTimes(1);
  });

  it("hands a replayed 202 to the reconcile as a replay", async () => {
    postSteer.mockResolvedValue(REPLAYED);
    const { ctx, hook } = delivery();
    await act(() => hook.result.current.onNew(message(DEPLOY)));
    expect(ctx.reconcileOptimistic).toHaveBeenCalledExactlyOnceWith(OPTIMISTIC_ROW, TURN_ID, true, null);
  });

  it("hands a folded 202 to the reconcile with the run it joined", async () => {
    postSteer.mockResolvedValue(FOLDED);
    const { ctx, hook } = delivery();
    await act(() => hook.result.current.onNew(message(DEPLOY)));
    expect(ctx.reconcileOptimistic).toHaveBeenCalledExactlyOnceWith(OPTIMISTIC_ROW, TURN_ID, false, RUN_TURN_ID);
  });

  it("a folded 202 that names no run reconciles as an ordinary send", async () => {
    postSteer.mockResolvedValue({ ok: true, data: { status: "accepted", turn_id: TURN_ID, replayed: false, disposition: "folded", folded_into_turn_id: null } });
    const { ctx, hook } = delivery();
    await act(() => hook.result.current.onNew(message(DEPLOY)));
    expect(ctx.reconcileOptimistic).toHaveBeenCalledExactlyOnceWith(OPTIMISTIC_ROW, TURN_ID, false, null);
  });

  it("ignores a Resend for a send the ledger no longer holds", () => {
    // Another tab dismissed it between this render and the click.
    const { ctx, hook } = delivery();
    act(() => hook.result.current.resend("op-dismissed-elsewhere"));
    expect(ctx.writers.find).toHaveBeenCalledWith("op-dismissed-elsewhere");
    expect(ctx.writers.begin).not.toHaveBeenCalled();
    expect(postSteer).not.toHaveBeenCalled();
  });

  it("delivers file-only transcript retries with uploadIds, shows saved upload previews, and preserves uploadIds on resend", async () => {
    const savedUpload = { id: "0190a3b4-0000-7000-8000-000000000010", name: "brief.pdf", media_type: "application/pdf", size_bytes: 128 };
    const appendOptimistic = vi.fn(() => OPTIMISTIC_ROW);
    postSteer
      .mockResolvedValueOnce(ACCEPTED)
      .mockResolvedValueOnce({ ok: false, error: "Connection dropped" })
      .mockResolvedValueOnce(ACCEPTED);
    const { ctx, hook } = delivery(appendOptimistic);
    const stored = new Map<string, PendingSend>();
    vi.mocked(ctx.writers.begin).mockImplementation((entry) => {
      stored.set(entry.operationId, { ...entry, state: PENDING_SEND_STATE.SENDING });
    });
    vi.mocked(ctx.writers.fail).mockImplementation((operationId, state) => {
      const prev = stored.get(operationId);
      if (prev) stored.set(operationId, { ...prev, state });
    });
    vi.mocked(ctx.writers.find).mockImplementation((operationId) => stored.get(operationId));

    await act(() => hook.result.current.onNew(message("", {
      [RETRIED_REQUEST]: {turnId: "failed-1"},
      [RETRIED_UPLOADS]: { ids: [savedUpload.id], uploads: [savedUpload] },
    })));
    expect(appendOptimistic).toHaveBeenCalledWith("", expect.any(String), undefined, [savedUpload]);
    expect(postSteer).toHaveBeenCalledWith(WORKSPACE, FLEET, "", expect.any(String), expect.any(AbortSignal), undefined, [savedUpload.id]);
    expect(ctx.writers.begin).toHaveBeenCalledWith(expect.objectContaining({ text: "", uploadIds: [savedUpload.id] }));

    await act(async () => {
      await expect(hook.result.current.onNew(message("", {
        [RETRIED_REQUEST]: {turnId: "failed-2"},
        [RETRIED_UPLOADS]: { ids: [savedUpload.id], uploads: [] },
      }))).rejects.toBeInstanceOf(MessageNotSentError);
    });
    const failedOp = sentId(2);
    expect(appendOptimistic).toHaveBeenLastCalledWith("", expect.any(String), undefined);
    await act(async () => hook.result.current.resend(failedOp));
    expect(postSteer).toHaveBeenNthCalledWith(3, WORKSPACE, FLEET, "", failedOp, expect.any(AbortSignal), undefined, [savedUpload.id]);
  });
});

describe("a send that is slow, dropped or cancelled", () => {
  it("a slow send stays out as long as it takes, and is accepted when the daemon answers", async () => {
    vi.useFakeTimers();
    const slow = Promise.withResolvers<typeof ACCEPTED>();
    postSteer.mockReturnValueOnce(slow.promise);
    const { ctx, hook } = delivery();
    const sent = hook.result.current.onNew(message(DEPLOY));
    await vi.advanceTimersByTimeAsync(LONG_MS);
    expect(ctx.writers.fail).not.toHaveBeenCalled();
    expect(signalOf(1).aborted).toBe(false);
    slow.resolve(ACCEPTED);
    await sent;
    expect(ctx.writers.settle).toHaveBeenCalledExactlyOnceWith(sentId(1));
    expect(sendsOut.ids().size).toBe(0);
  });

  it("a cancelled send is aborted on the wire and reads as unconfirmed, for the daemon may hold it", async () => {
    postSteer.mockReturnValueOnce(never());
    const { ctx, hook } = delivery();
    const sent = hook.result.current.onNew(message(DEPLOY)).catch((error: unknown) => error);
    await vi.waitFor(() => expect(postSteer).toHaveBeenCalledTimes(1));
    sendsOut.cancel(sentId(1));
    expect(await sent).toBeInstanceOf(MessageNotSentError);
    expect(signalOf(1).aborted).toBe(true);
    expect(ctx.writers.fail).toHaveBeenCalledExactlyOnceWith(sentId(1), PENDING_SEND_STATE.UNKNOWN);
    expect(ctx.discardOptimistic).toHaveBeenCalledWith(OPTIMISTIC_ROW);
    expect(ctx.writers.settle).not.toHaveBeenCalled();
    expect(sendsOut.ids().size).toBe(0);
  });

  it("leaves the entry unknown when the connection drops instead of answering", async () => {
    postSteer.mockRejectedValueOnce(new Error("socket closed"));
    const { ctx, hook } = delivery();
    await expect(hook.result.current.onNew(message(DEPLOY))).rejects.toBeInstanceOf(MessageNotSentError);
    expect(ctx.writers.fail).toHaveBeenCalledExactlyOnceWith(sentId(1), PENDING_SEND_STATE.UNKNOWN);
  });

  it("cancelling a send frees the one waiting behind it", async () => {
    postSteer.mockReturnValueOnce(never()).mockResolvedValueOnce(ACCEPTED);
    const { ctx, hook } = delivery();
    void hook.result.current.onNew(message(DEPLOY)).catch(() => undefined);
    const second = hook.result.current.onNew(message(STOP));
    await vi.waitFor(() => expect(postSteer).toHaveBeenCalledTimes(1));
    sendsOut.cancel(sentId(1));
    await second;
    expect(postSteer).toHaveBeenLastCalledWith(WORKSPACE, FLEET, STOP, expect.any(String), expect.any(AbortSignal));
    expect(signalOf(2).aborted).toBe(false);
    expect(ctx.writers.settle).toHaveBeenCalledExactlyOnceWith(sentId(2));
  });

  it("ends a send cancelled before its turn as not sent, without ever sending it", async () => {
    const first = Promise.withResolvers<typeof ACCEPTED>();
    postSteer.mockReturnValueOnce(first.promise);
    const { ctx, hook } = delivery();
    const ahead = hook.result.current.onNew(message(DEPLOY));
    const queued = hook.result.current.onNew(message(STOP)).catch((error: unknown) => error);
    const queuedId = vi.mocked(ctx.writers.begin).mock.calls[1]?.[0].operationId ?? "";
    sendsOut.cancel(queuedId);
    // Its draft comes back at once, and its entry reads not sent: it never left.
    expect(await queued).toBeInstanceOf(MessageNotSentError);
    expect(ctx.writers.fail).toHaveBeenCalledExactlyOnceWith(queuedId, PENDING_SEND_STATE.REFUSED);
    // Its turn, when it comes, sends nothing.
    first.resolve(ACCEPTED);
    await ahead;
    await Promise.resolve();
    expect(postSteer).toHaveBeenCalledTimes(1);
    expect(ctx.writers.fail).toHaveBeenCalledTimes(1);
  });
});

describe("a send the daemon refuses", () => {
  it("keeps the daemon's own sentence for a text it refused", async () => {
    postSteer.mockResolvedValueOnce({ ok: false, error: "Your message is too long.", status: 400, errorCode: "UZ-REQ-004" });
    const { ctx, hook } = delivery();
    await expect(hook.result.current.onNew(message(DEPLOY))).rejects.toBeInstanceOf(MessageNotSentError);
    expect(ctx.writers.fail).toHaveBeenCalledExactlyOnceWith(sentId(1), PENDING_SEND_STATE.REFUSED, "Your message is too long.");
  });
});

describe("a reused operation id", () => {
  it("test_operation_conflict_offers_no_resend", async () => {
    postSteer.mockResolvedValue(OPERATION_CONFLICT);
    const { ctx, hook } = delivery();
    await expect(hook.result.current.onNew(message(DEPLOY))).rejects.toBeInstanceOf(MessageNotSentError);
    expect(ctx.writers.fail).toHaveBeenCalledWith(sentId(1), PENDING_SEND_STATE.CONFLICT);
  });

  it("test_conflict_draft_mints_a_new_id", async () => {
    postSteer.mockResolvedValueOnce(OPERATION_CONFLICT).mockResolvedValueOnce(ACCEPTED);
    const { ctx, hook } = delivery();
    ledgerOf(ctx.writers);
    await expect(hook.result.current.onNew(message(DEPLOY))).rejects.toBeInstanceOf(MessageNotSentError);
    // The same draft, restored and sent unchanged: a new message, not a replay.
    act(() => hook.result.current.noteRestored(sentId(1), DEPLOY));
    await act(() => hook.result.current.onNew(message(DEPLOY)));
    expectSentAgainAsNew(DEPLOY);
  });

  it("sends a conflict's text as new from the notice and dismisses the spent id", async () => {
    postSteer.mockResolvedValueOnce(OPERATION_CONFLICT).mockResolvedValueOnce(ACCEPTED);
    const { ctx, hook } = delivery();
    ledgerOf(ctx.writers);
    await expect(hook.result.current.onNew(message(DEPLOY))).rejects.toBeInstanceOf(MessageNotSentError);
    await act(async () => hook.result.current.resend(sentId(1)));
    expect(ctx.writers.dismiss).toHaveBeenCalledWith(sentId(1));
    expectSentAgainAsNew(DEPLOY);
  });

  it("test_composer_send_retires_its_conflict: dismisses a conflict whose text the composer sends, so its Send as new cannot send it twice", async () => {
    postSteer.mockResolvedValueOnce(OPERATION_CONFLICT).mockResolvedValue(ACCEPTED);
    const { ctx, hook } = delivery();
    ledgerOf(ctx.writers);
    await expect(hook.result.current.onNew(message(DEPLOY))).rejects.toBeInstanceOf(MessageNotSentError);
    // Typed again rather than restored: a new id, and the conflict is spent.
    await act(() => hook.result.current.onNew(message(DEPLOY)));
    expect(ctx.writers.dismiss).toHaveBeenCalledExactlyOnceWith(sentId(1));
    expectSentAgainAsNew(DEPLOY);
    // The notice's button, pressed late, finds nothing to send.
    await act(async () => hook.result.current.resend(sentId(1)));
    expect(postSteer).toHaveBeenCalledTimes(2);
  });

  it("sends nothing, and dismisses nothing, when no new id can be minted", async () => {
    postSteer.mockResolvedValueOnce(OPERATION_CONFLICT);
    const { ctx, hook } = delivery();
    ledgerOf(ctx.writers);
    await expect(hook.result.current.onNew(message(DEPLOY))).rejects.toBeInstanceOf(MessageNotSentError);
    mint.unavailable = true;
    act(() => hook.result.current.resend(sentId(1)));
    await expect(hook.result.current.onNew(message(DEPLOY))).rejects.toBeInstanceOf(MessageNotSentError);
    expect(ctx.writers.dismiss).not.toHaveBeenCalled();
    expect(postSteer).toHaveBeenCalledTimes(1);
  });
});

describe("a send's performance marks", () => {
  it("test_delivery_marks_send_accepted_first_frame_complete: one send leaves each mark under its id, in order", async () => {
    postSteer.mockResolvedValue(ACCEPTED);
    const { hook } = delivery();
    await act(() => hook.result.current.onNew(message(DEPLOY)));
    sendMarks.frame(chunkOf(TURN_ID));
    sendMarks.frame(chunkOf(TURN_ID));
    sendMarks.frame(completionOf(TURN_ID));
    expect(markedSends()).toEqual(IN_ORDER.map((name) => [name, sentId(1)]));
  });

  it("two overlapping sends leave eight marks, four per id, each id's in order", async () => {
    const SECOND_TURN_ID = "1790573387481-567";
    let answerFirst: (result: typeof ACCEPTED) => void = () => undefined;
    postSteer.mockImplementationOnce(() => new Promise((resolve) => { answerFirst = resolve; }));
    postSteer.mockResolvedValueOnce({ ok: true, data: { status: "accepted", turn_id: SECOND_TURN_ID, replayed: false } });
    const { hook } = delivery();
    const first = hook.result.current.onNew(message(DEPLOY));
    const second = hook.result.current.onNew(message(STOP));
    // The first steer goes out on the queue's next turn; answer it once it has.
    await vi.waitFor(() => expect(postSteer).toHaveBeenCalledTimes(1));
    await act(async () => {
      answerFirst(ACCEPTED);
      await Promise.all([first, second]);
    });
    for (const frame of [chunkOf(SECOND_TURN_ID), chunkOf(TURN_ID), completionOf(SECOND_TURN_ID), completionOf(TURN_ID)]) sendMarks.frame(frame);
    const marks = markedSends();
    expect(marks).toHaveLength(2 * IN_ORDER.length);
    for (const operationId of [sentId(1), sentId(2)]) {
      expect(marks.filter(([, id]) => id === operationId).map(([name]) => name)).toEqual(IN_ORDER);
    }
  });

  it("a send still settles when the browser refuses every mark", async () => {
    const refuse = vi.spyOn(performance, "mark").mockImplementation(() => {
      throw new TypeError("User Timing refused");
    });
    try {
      postSteer.mockResolvedValue(ACCEPTED);
      const { ctx, hook } = delivery();
      await act(() => hook.result.current.onNew(message(DEPLOY)));
      expect(ctx.writers.settle).toHaveBeenCalledTimes(1);
      expect(ctx.reconcileOptimistic).toHaveBeenCalledTimes(1);
    } finally {
      refuse.mockRestore();
    }
  });
});
