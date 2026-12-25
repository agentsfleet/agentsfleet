import { beforeEach, describe, expect, it, vi } from "vitest";
import { FRAME_KIND } from "@/lib/api/turns-types";
import { getSnapshot, retryConnection, subscribe } from "@/tests/helpers/fleet-streams";
import { createEntry } from "./fleet-stream-entry";
import { applyFinalReply, applyFinalReplyText, applyReplyDelta } from "./fleet-stream-reply-frames";
import { mergeBackfill } from "./fleet-stream-frames";
import { rowToTurn, type FleetTurn } from "./fleet-stream-row";
import { dispatchReplyFrame, setTurnDetailReader, type TurnDetailReader } from "./fleet-stream-reply-registry";
import { recoverFinalReply, refreshSavedTrace } from "./fleet-stream-detail-recovery";
import { setupRegistryTests, row, sourceAt, WS, Z_A } from "@/tests/helpers/fleet-stream-registry-fixtures";
import { setupBackfillTests, fetchSpy, flushBackfill, pageWith, reconnect, MISSED_AT_MS, SEED_AT_MS } from "@/tests/helpers/fleet-stream-backfill-fixtures";
import { failedAction, fleetActionsMock, getFleetTurnActionMock, resetFleetTurnAction } from "@/tests/helpers/fleet-stream-reply-action-mock";

setupRegistryTests();
setupBackfillTests();
beforeEach(() => {
  resetFleetTurnAction();
  setTurnDetailReader(fleetActionsMock().getFleetTurnAction as TurnDetailReader);
});

describe("fleet stream reply delivery", () => {
  it("ignores a late inline ending after its row was removed", () => {
    expect(applyFinalReplyText([], "missing", "late")).toEqual([]);
  });

  it("settles a typed draft from inline final text without a detail request or recovery state", async () => {
    vi.useRealTimers();
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    source.emit({ kind: FRAME_KIND.CHUNK, turn_id: "evt_inline", text: "Draft", text_kind: "answer", stream_start: true, stream_contiguous: true, stream_seq: 0 });
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.reply).toBe("Draft"));
    source.emit({ kind: FRAME_KIND.TURN_COMPLETE, turn_id: "evt_inline", status: "processed", final_reply: "Saved answer" });
    source.emit({ kind: FRAME_KIND.CHUNK, turn_id: "evt_inline", text: "PRIVATE late", text_kind: "answer", stream_contiguous: true, stream_seq: 1 });
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.reply).toBe("Saved answer"));
    expect(getSnapshot(Z_A).turns[0]?.replyRecovering).toBe(false);
    expect(getFleetTurnActionMock).not.toHaveBeenCalled();
    expect(JSON.stringify(getSnapshot(Z_A))).not.toContain("PRIVATE");
    release();
  });

  it("recovers an answered gate after an inline completion and keeps it across a list refresh", async () => {
    const parent = "0199a801-1000-7000-8000-000000000008";
    const actor = `continuation:${parent}`;
    const turnId = "answer-turn";
    const request = JSON.stringify({message: "Use ISO dates.", asked_turn_id: parent});
    const saved = row({turn_id: turnId, actor, event_type: "continuation", request_json: request, response_text: "Dates updated."});
    getFleetTurnActionMock.mockResolvedValueOnce({ok: true, data: saved});
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    source.emit({kind: FRAME_KIND.TURN_RECEIVED, turn_id: turnId, actor, event_type: saved.event_type, created_at: saved.created_at});
    expect(getSnapshot(Z_A).turns[0]?.text).toBe("Run resumed");
    const complete = {kind: FRAME_KIND.TURN_COMPLETE, turn_id: turnId, status: "processed", final_reply: "Dates updated."} as const;
    source.emit(complete);
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.custom?.requestJson).toBe(request));
    const listRow = row({turn_id: turnId, actor, event_type: "continuation", response_text: null});
    const turns = mergeBackfill(getSnapshot(Z_A).turns, [listRow]);
    expect(turns[0]).toMatchObject({reply: "Dates updated.", custom: {requestJson: request}});
    source.emit(complete);
    expect(getFleetTurnActionMock).toHaveBeenCalledTimes(1);
    release();
  });

  it("accepts an authoritative empty final reply without fetching detail", () => {
    const entry = createEntry(WS, []);
    let turns: FleetTurn[] = applyReplyDelta([], "evt_empty", { answer: "draft", reasoning: "", thinking: false });
    const apply = vi.fn((next: (prev: FleetTurn[]) => FleetTurn[]) => { turns = next(turns); });
    dispatchReplyFrame(entry, Z_A, { kind: FRAME_KIND.TURN_COMPLETE, turn_id: "evt_empty", status: "processed", final_reply: "" }, apply, () => true);
    expect(turns[0]?.reply).toBe("");
    expect(turns[0]?.replyRecovering).toBe(false);
    expect(getFleetTurnActionMock).not.toHaveBeenCalled();
  });

  it("test_settle_rereads_the_trace_after_closing_a_call", async () => {
    // The answer arrives inline, but the turn closed a call it never heard
    // end: one read of the saved row says how the call really went.
    const entry = createEntry(WS, []);
    const open: FleetTurn = { ...rowToTurn(row({ turn_id: "evt_tools", status: "received" })), tools: [{ name: "http_request", callId: "f1:0", startedAtMs: 1, ms: null, done: false }] };
    let turns: FleetTurn[] = [open];
    const apply = vi.fn((next: (prev: FleetTurn[]) => FleetTurn[]) => { turns = next(turns); });
    const saved = { name: "http_request", call_id: "f1:0", arguments: {}, status: "succeeded", duration_ms: 40 };
    getFleetTurnActionMock.mockResolvedValueOnce({ ok: true, data: row({ turn_id: "evt_tools", status: "processed", response_text: "Done.", tool_calls: { calls: [saved] } }) });
    dispatchReplyFrame(entry, Z_A, { kind: FRAME_KIND.TURN_COMPLETE, turn_id: "evt_tools", status: "processed", final_reply: "Done." }, apply, () => true);
    // The guess shows until the read lands, then the saved outcome replaces it.
    expect(turns[0]?.tools?.[0]).toMatchObject({ status: "interrupted", closedAtSettle: true });
    await vi.waitFor(() => expect(turns[0]?.tools?.[0]).toMatchObject({ status: "succeeded", ms: 40 }));
    expect(turns[0]?.tools?.[0]?.closedAtSettle).toBeUndefined();
    expect(getFleetTurnActionMock).toHaveBeenCalledTimes(1);
  });

  it("test_settle_retries_a_failed_trace_read", async () => {
    // The first read of the saved row fails. The guess and the answer stand
    // meanwhile; the next read, a beat later, says how the call really went.
    vi.useRealTimers();
    const entry = createEntry(WS, []);
    let turns: FleetTurn[] = [{ ...rowToTurn(row({ turn_id: "evt_tools", status: "received" })), tools: [{ name: "http_request", callId: "f1:0", startedAtMs: 1, ms: null, done: false }] }];
    const apply = vi.fn((next: (prev: FleetTurn[]) => FleetTurn[]) => { turns = next(turns); });
    const saved = { name: "http_request", call_id: "f1:0", arguments: {}, status: "succeeded", duration_ms: 40 };
    getFleetTurnActionMock
      .mockRejectedValueOnce(new Error("offline"))
      .mockResolvedValueOnce({ ok: true, data: row({ turn_id: "evt_tools", status: "processed", response_text: "Done.", tool_calls: { calls: [saved] } }) });
    dispatchReplyFrame(entry, Z_A, { kind: FRAME_KIND.TURN_COMPLETE, turn_id: "evt_tools", status: "processed", final_reply: "Done." }, apply, () => true);
    expect(getFleetTurnActionMock).toHaveBeenCalledTimes(1);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(turns[0]?.tools?.[0]).toMatchObject({ status: "interrupted", closedAtSettle: true });
    expect(turns[0]?.reply).toBe("Done.");
    await vi.waitFor(() => expect(turns[0]?.tools?.[0]).toMatchObject({ status: "succeeded", ms: 40 }));
    expect(turns[0]?.tools?.[0]?.closedAtSettle).toBeUndefined();
    expect(getFleetTurnActionMock).toHaveBeenCalledTimes(2);
  });

  it("should read the saved trace once per turn, however often its completion repeats", async () => {
    vi.useRealTimers();
    const entry = createEntry(WS, []);
    let turns: FleetTurn[] = [{ ...rowToTurn(row({ turn_id: "evt_tools", status: "received" })), tools: [{ name: "http_request", callId: "f1:0", startedAtMs: 1, ms: null, done: false }] }];
    const apply = (next: (prev: FleetTurn[]) => FleetTurn[]) => { turns = next(turns); };
    // A row with no trace keeps the guess, so every repeat still finds a call closed unheard.
    getFleetTurnActionMock.mockResolvedValue({ ok: true, data: row({ turn_id: "evt_tools", status: "processed", tool_calls: null }) });
    const complete = { kind: FRAME_KIND.TURN_COMPLETE, turn_id: "evt_tools", status: "processed", final_reply: "Done." } as const;
    dispatchReplyFrame(entry, Z_A, complete, apply, () => true);
    dispatchReplyFrame(entry, Z_A, complete, apply, () => true);
    await vi.waitFor(() => expect(getFleetTurnActionMock).toHaveBeenCalledTimes(1));
    await new Promise((resolve) => setTimeout(resolve, 0));
    dispatchReplyFrame(entry, Z_A, complete, apply, () => true);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(turns[0]?.tools?.[0]).toMatchObject({ closedAtSettle: true });
    expect(getFleetTurnActionMock).toHaveBeenCalledTimes(1);
  });

  it("should stop re-reading a trace whose turn is gone, and mark nothing", async () => {
    vi.useRealTimers();
    const entry = createEntry(WS, []);
    let reads = 0;
    const read: TurnDetailReader = async () => {
      reads += 1;
      return { ok: false, error: "gone", status: 410 };
    };
    const apply = vi.fn();
    refreshSavedTrace(entry, Z_A, "evt_tools", apply, () => true, read);
    await vi.waitFor(() => expect(reads).toBe(1));
    // Past the first retry beat, still one read: the answer is on screen, and
    // there is nothing to mark gone.
    await new Promise((resolve) => setTimeout(resolve, 150));
    expect(reads).toBe(1);
    expect(apply).not.toHaveBeenCalled();
  });

  it("should contain a recovery whose update throws, and release its turn", async () => {
    vi.useRealTimers();
    const unhandled = vi.fn();
    process.on("unhandledRejection", unhandled);
    try {
      const entry = createEntry(WS, []);
      const read: TurnDetailReader = async () => ({ ok: true, data: row({ turn_id: "evt_tools", status: "processed" }) });
      const apply = vi.fn(() => { throw new Error("the update failed"); });
      recoverFinalReply(entry, Z_A, "evt_tools", apply, () => true, read);
      expect(entry.replyRecoveries.has("evt_tools")).toBe(true);
      await vi.waitFor(() => expect(entry.replyRecoveries.has("evt_tools")).toBe(false));
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(apply).toHaveBeenCalledTimes(1);
      expect(unhandled).not.toHaveBeenCalled();
    } finally {
      process.off("unhandledRejection", unhandled);
    }
  });

  it("should contain a refresh whose update throws, leaving no rejection unhandled", async () => {
    vi.useRealTimers();
    const unhandled = vi.fn();
    process.on("unhandledRejection", unhandled);
    try {
      const read: TurnDetailReader = async () => ({ ok: true, data: row({ turn_id: "evt_tools", status: "processed" }) });
      const apply = vi.fn(() => { throw new Error("the update failed"); });
      refreshSavedTrace(createEntry(WS, []), Z_A, "evt_tools", apply, () => true, read);
      await vi.waitFor(() => expect(apply).toHaveBeenCalledTimes(1));
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(unhandled).not.toHaveBeenCalled();
    } finally {
      process.off("unhandledRejection", unhandled);
    }
  });

  it("should read nothing without a reader, and apply nothing once the entry is gone", async () => {
    vi.useRealTimers();
    const open = () => [{ ...rowToTurn(row({ turn_id: "evt_tools", status: "received" })), tools: [{ name: "http_request", callId: "f1:0", startedAtMs: 1, ms: null, done: false }] }];
    const complete = { kind: FRAME_KIND.TURN_COMPLETE, turn_id: "evt_tools", status: "processed", final_reply: "Done." } as const;
    setTurnDetailReader(null);
    let turns: FleetTurn[] = open();
    dispatchReplyFrame(createEntry(WS, []), Z_A, complete, (next) => { turns = next(turns); }, () => true);
    expect(turns[0]?.tools?.[0]).toMatchObject({ closedAtSettle: true });
    setTurnDetailReader(fleetActionsMock().getFleetTurnAction as TurnDetailReader);
    getFleetTurnActionMock.mockResolvedValueOnce({ ok: true, data: row({ turn_id: "evt_tools", status: "processed", tool_calls: { calls: [] } }) });
    let current = true;
    const apply = vi.fn((next: (prev: FleetTurn[]) => FleetTurn[]) => { turns = next(turns); });
    turns = open();
    dispatchReplyFrame(createEntry(WS, []), Z_A, complete, apply, () => current);
    current = false;
    await vi.waitFor(() => expect(getFleetTurnActionMock).toHaveBeenCalledTimes(1));
    await new Promise((resolve) => setTimeout(resolve, 0));
    // Only the settle itself applied; the read landed for an entry no longer shown.
    expect(apply).toHaveBeenCalledTimes(1);
  });

  it("keeps unrelated rows while opening an orphan and ignores a late final reply", () => {
    const prior = applyReplyDelta([], "unrelated", { answer: "Earlier", reasoning: "", thinking: false });
    const opened = applyReplyDelta(prior, "orphan", { answer: "", reasoning: "Working", thinking: true });
    expect(opened.map((turn) => turn.id)).toEqual(["unrelated", "orphan"]);
    expect(opened[0]?.reply).toBe("Earlier");
    expect(opened[1]).toMatchObject({ reasoning: "Working", thinking: true });
    const recovered = applyFinalReply(opened, row({ turn_id: "expired", response_text: "Late answer" }));
    expect(recovered.find((turn) => turn.id === "expired")?.reply).toBe("Late answer");
    expect(applyFinalReply(opened, row({ turn_id: "orphan", response_text: null }))[1]?.reply).toBe("");
  });

  it("drops parser callbacks once their registry entry has been replaced", async () => {
    vi.useRealTimers();
    const entry = createEntry(WS, []);
    const apply = vi.fn();
    dispatchReplyFrame(entry, Z_A, { kind: FRAME_KIND.CHUNK, turn_id: "stale", text: "Private", text_kind: "answer", stream_start: true, stream_contiguous: true, stream_seq: 0 }, apply, () => false);
    await entry.replyStreams.get("stale")!.finish();
    expect(apply).not.toHaveBeenCalled();
  });

  it("ignores a completed decoder after its registry entry expires", async () => {
    vi.useRealTimers();
    const entry = createEntry(WS, []);
    const apply = vi.fn();
    dispatchReplyFrame(entry, Z_A, { kind: FRAME_KIND.CHUNK, turn_id: "stale", text: "Visible", text_kind: "answer", stream_start: true, stream_contiguous: true, stream_seq: 0 }, apply, () => true);
    await vi.waitFor(() => expect(apply).toHaveBeenCalled());
    apply.mockClear();
    dispatchReplyFrame(entry, Z_A, { kind: FRAME_KIND.TURN_COMPLETE, turn_id: "stale", status: "processed" }, apply, () => false);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(apply).not.toHaveBeenCalled();
  });

  it("settles a lost completion from the terminal backfill row", async () => {
    getFleetTurnActionMock.mockResolvedValue({ ok: true, data: row({ turn_id: "evt_lost", response_text: "Recovered after gap" }) });
    fetchSpy.mockResolvedValueOnce(pageWith([row({ turn_id: "evt_lost", created_at: new Date(MISSED_AT_MS).toISOString(), response_text: null })]));
    const release = subscribe(WS, Z_A, [row({ turn_id: "evt_seed", created_at: new Date(SEED_AT_MS).toISOString() })], () => {});
    sourceAt(0).emit({ text_kind: "answer", kind: FRAME_KIND.CHUNK, turn_id: "evt_lost", text: "<tool_result>PRIVATE" });
    reconnect();
    await flushBackfill();
    expect(getFleetTurnActionMock).toHaveBeenCalledWith(WS, Z_A, "evt_lost", expect.any(AbortSignal));
    expect(getSnapshot(Z_A).turns.find((turn) => turn.id === "evt_lost")?.reply).toBe("Recovered after gap");
    expect(JSON.stringify(getSnapshot(Z_A))).not.toContain("PRIVATE");
    release();
  });

  it("never displays a late subscriber's mid-tool JSON and recovers the final answer", async () => {
    vi.useRealTimers();
    getFleetTurnActionMock.mockResolvedValue({ ok: true, data: row({ turn_id: "evt_late", response_text: "Safe final answer" }) });
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    source.emit({ text_kind: "answer",
      kind: FRAME_KIND.CHUNK,
      turn_id: "evt_late",
      text: '{"name":"memory_recall","arguments":{"query":"PRIVATE"}}',
      stream_start: false,
    });
    source.emit({ text_kind: "answer", kind: FRAME_KIND.CHUNK, turn_id: "evt_late", text: "PRIVATE continuation", stream_start: false });
    expect(JSON.stringify(getSnapshot(Z_A))).not.toContain("PRIVATE");
    source.emit({ kind: FRAME_KIND.TURN_COMPLETE, turn_id: "evt_late", status: "processed" });
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.reply).toBe("Safe final answer"));
    expect(JSON.stringify(getSnapshot(Z_A))).not.toContain("PRIVATE");
    release();
  });

  it("recovers the durable answer after a runner loses a middle chunk", async () => {
    vi.useRealTimers();
    getFleetTurnActionMock.mockResolvedValue({ ok: true, data: row({ turn_id: "evt_pipe_gap", response_text: "Recovered answer" }) });
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    source.emit({ kind: FRAME_KIND.CHUNK, turn_id: "evt_pipe_gap", text: "Safe ", text_kind: "answer", stream_start: true, stream_contiguous: true, stream_seq: 0 });
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.reply).toBe("Safe "));
    source.emit({ text_kind: "answer", kind: FRAME_KIND.CHUNK, turn_id: "evt_pipe_gap", text: "PRIVATE mid-tool JSON", stream_start: false, stream_contiguous: false });
    source.emit({ kind: FRAME_KIND.TURN_COMPLETE, turn_id: "evt_pipe_gap", status: "processed" });
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.reply).toBe("Recovered answer"));
    expect(JSON.stringify(getSnapshot(Z_A))).not.toContain("PRIVATE");
    release();
  });

  it("hides a downstream missing batch before its tool bytes reach the decoder", async () => {
    vi.useRealTimers();
    getFleetTurnActionMock.mockResolvedValue({ ok: true, data: row({ turn_id: "evt_batch_gap", response_text: "Durable answer" }) });
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    source.emit({ kind: FRAME_KIND.CHUNK, turn_id: "evt_batch_gap", text: "Checking ", text_kind: "answer", stream_start: true, stream_contiguous: true, stream_seq: 0 });
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.reply).toBe("Checking "));
    // Sequence 1 contained the tool opener; publication lost that whole batch.
    source.emit({ text_kind: "answer", kind: FRAME_KIND.CHUNK, turn_id: "evt_batch_gap", text: '{"secret":"PRIVATE"}', stream_seq: 2 });
    expect(JSON.stringify(getSnapshot(Z_A))).not.toContain("PRIVATE");
    source.emit({ kind: FRAME_KIND.TURN_COMPLETE, turn_id: "evt_batch_gap", status: "processed" });
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.reply).toBe("Durable answer"));
    release();
  });

  it("replaces a partial draft when only the final chunk was lost", async () => {
    vi.useRealTimers();
    getFleetTurnActionMock.mockResolvedValue({ ok: true, data: row({ turn_id: "evt_last_gap", response_text: "Safe completed" }) });
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    source.emit({ kind: FRAME_KIND.CHUNK, turn_id: "evt_last_gap", text: "Safe ", text_kind: "answer", stream_start: true, stream_contiguous: true, stream_seq: 0 });
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.reply).toBe("Safe "));
    source.emit({ kind: FRAME_KIND.TURN_COMPLETE, turn_id: "evt_last_gap", status: "processed" });
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.reply).toBe("Safe completed"));
    release();
  });

  it("recovers a completed reply when every chunk was lost or the viewer joined late", async () => {
    vi.useRealTimers();
    getFleetTurnActionMock.mockResolvedValue({ ok: true, data: row({ turn_id: "evt_no_chunks", response_text: "Complete answer" }) });
    const release = subscribe(WS, Z_A, [], () => {});
    sourceAt(0).emit({ kind: FRAME_KIND.TURN_COMPLETE, turn_id: "evt_no_chunks", status: "processed", actor: "fleet", created_at: new Date().toISOString() });
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.reply).toBe("Complete answer"));
    release();
  });

  it("drops an unclassified chunk when the final row read fails", async () => {
    vi.useRealTimers();
    failedAction.enabled = true;
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    source.emitNamed(FRAME_KIND.CHUNK, JSON.stringify({kind: FRAME_KIND.CHUNK, turn_id: "evt_read_failure", text: "<tool_result>PRIVATE"}));
    source.emit({ kind: FRAME_KIND.TURN_COMPLETE, turn_id: "evt_read_failure", status: "processed" });
    await vi.waitFor(() => expect(failedAction.calls).toBe(1));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(JSON.stringify(getSnapshot(Z_A))).not.toContain("PRIVATE");
    release();
  });

  it("shows answer bytes before completion and settles the same turn", async () => {
    vi.useRealTimers();
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    source.emit({ kind: FRAME_KIND.TURN_RECEIVED, turn_id: "evt_live", actor: "fleet" });
    source.emit({ kind: FRAME_KIND.CHUNK, turn_id: "evt_live", text: "Hel", text_kind: "answer", stream_start: true, stream_contiguous: true, stream_seq: 0 });
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.reply).toBe("Hel"));
    expect(getSnapshot(Z_A).turns[0]?.status).toBe("received");
    source.emit({ kind: FRAME_KIND.CHUNK, turn_id: "evt_live", text: "lo", text_kind: "answer", stream_contiguous: true, stream_seq: 1 });
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.reply).toBe("Hello"));
    source.emit({ kind: FRAME_KIND.TURN_COMPLETE, turn_id: "evt_live", status: "processed" });
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.status).toBe("processed"));
    expect(getSnapshot(Z_A).turns[0]?.reply).toBe("Hello");
    release();
  });

  it("renders typed reasoning and answer while keeping old raw tool frames hidden", async () => {
    vi.useRealTimers();
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    source.emit({ kind: FRAME_KIND.CHUNK, turn_id: "evt_orphan", text: "Checking Done.", text_kind: "reasoning", stream_start: true, stream_contiguous: true, stream_seq: 0 });
    source.emit({ kind: FRAME_KIND.CHUNK, turn_id: "evt_orphan", text: "Answer.", text_kind: "answer", stream_contiguous: true, stream_seq: 1 });
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.reply).toBe("Answer."));
    expect(getSnapshot(Z_A).turns[0]?.reasoning).toBe("Checking Done.");
    source.emit({ kind: FRAME_KIND.TURN_COMPLETE, turn_id: "evt_orphan", status: "processed", final_reply: "Answer." });
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.reply).toBe("Answer."));
    expect(getSnapshot(Z_A).turns[0]?.reasoning).toBe("Checking Done.");
    expect(JSON.stringify(getSnapshot(Z_A))).not.toContain("PRIVATE");
    source.emit({ text_kind: "answer", kind: FRAME_KIND.CHUNK, turn_id: "evt_orphan", text: "<tool_call>PRIVATE", stream_seq: 2 });
    expect(JSON.stringify(getSnapshot(Z_A))).not.toContain("PRIVATE");
    release();
  });

  it("reads the durable final answer after an ambiguous tool result", async () => {
    vi.useRealTimers();
    getFleetTurnActionMock.mockResolvedValue({ ok: true, data: row({ turn_id: "evt_result", response_text: "Final answer" }) });
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    source.emit({ kind: FRAME_KIND.TURN_RECEIVED, turn_id: "evt_result", actor: "fleet" });
    source.emit({ text_kind: "answer", kind: FRAME_KIND.CHUNK, turn_id: "evt_result", text: "<think>Checking <tool_result>echo </tool_result> PRIVATE" });
    source.emit({ text_kind: "answer", kind: FRAME_KIND.CHUNK, turn_id: "evt_result", text: "</tool_result> Done.</think>Raw answer." });
    source.emit({ kind: FRAME_KIND.TURN_COMPLETE, turn_id: "evt_result", status: "processed" });
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.reply).toBe("Final answer"));
    expect(getFleetTurnActionMock).toHaveBeenCalledWith(WS, Z_A, "evt_result", expect.any(AbortSignal));
    expect(JSON.stringify(getSnapshot(Z_A))).not.toContain("PRIVATE");
    release();
  });

  it("restores literal HTML code after the live safety parser pauses", async () => {
    vi.useRealTimers();
    getFleetTurnActionMock.mockResolvedValue({ ok: true, data: row({ turn_id: "evt_html", response_text: "Use `<div>` in JSX." }) });
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    source.emit({ text_kind: "answer", kind: FRAME_KIND.CHUNK, turn_id: "evt_html", text: "Use `<div>` in JSX." });
    source.emit({ kind: FRAME_KIND.TURN_COMPLETE, turn_id: "evt_html", status: "processed" });
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.reply).toBe("Use `<div>` in JSX."));
    release();
  });

  it("suppresses resumed raw bytes after a connection gap", async () => {
    vi.useRealTimers();
    getFleetTurnActionMock.mockResolvedValue({ ok: true, data: row({ turn_id: "evt_gap", response_text: "Recovered answer" }) });
    const release = subscribe(WS, Z_A, [], () => {});
    sourceAt(0).emit({ kind: FRAME_KIND.CHUNK, turn_id: "evt_gap", text: "Safe ", text_kind: "answer", stream_start: true, stream_contiguous: true, stream_seq: 0 });
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.reply).toBe("Safe "));
    sourceAt(0).fail();
    retryConnection(Z_A);
    const recovered = sourceAt(-1);
    recovered.emit({ text_kind: "answer", kind: FRAME_KIND.CHUNK, turn_id: "evt_gap", text: "PRIVATE continuation" });
    recovered.emit({ kind: FRAME_KIND.TURN_COMPLETE, turn_id: "evt_gap", status: "processed" });
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]?.reply).toBe("Recovered answer"));
    expect(JSON.stringify(getSnapshot(Z_A))).not.toContain("PRIVATE");
    release();
  });
});
