import { beforeEach, describe, expect, it, vi } from "vitest";
import { FRAME_KIND } from "@/lib/api/turns-types";
import { setupBackfillTests, fetchSpy, flushBackfill, pageWith, reconnect, MISSED_AT_MS, SEED_AT_MS } from "@/tests/helpers/fleet-stream-backfill-fixtures";
import { appendOptimistic, discardOptimistic, reconcileOptimistic, getSnapshot, reconcileServerRows, subscribe } from "@/tests/helpers/fleet-streams";
import { setupRegistryTests, row, sourceAt, WS, Z_A } from "@/tests/helpers/fleet-stream-registry-fixtures";
import { fleetActionsMock, getFleetTurnActionMock, resetFleetTurnAction } from "@/tests/helpers/fleet-stream-reply-action-mock";
import { createEntry } from "./fleet-stream-entry";
import { mergeBackfill } from "./fleet-stream-frames";
import { readMissingBodies } from "./fleet-stream-detail-recovery";
import { REPLY_STALL_MS, setTurnDetailReader, type TurnDetailReader } from "./fleet-stream-reply-registry";
import type { FleetTurn } from "./fleet-stream-row";

setupRegistryTests();
beforeEach(() => {
  resetFleetTurnAction();
  setTurnDetailReader(fleetActionsMock().getFleetTurnAction as TurnDetailReader);
});

describe("Saved receipts in live conversations", () => {
  it("stops retrying an inline answer's trace when refresh brings the recorded files", async () => {
    const answer = "[Report](/workspace/report.csv)";
    const saved = row({actor: "steer:operator", request_json: JSON.stringify({message: "Check"}), response_text: answer,
      artifacts: [{id: "0199a801-1000-7000-8000-0000000000f3", reference: "/workspace/report.csv", available: true, sha256: "0".repeat(64), size_bytes: 5}]});
    getFleetTurnActionMock.mockResolvedValue({ok: false, status: 503});
    const release = subscribe(WS, Z_A, [row({status: "received", response_text: null})], () => {});
    sourceAt(0).emit({kind: FRAME_KIND.TURN_COMPLETE, turn_id: saved.turn_id, status: "processed", final_reply: answer});
    await vi.advanceTimersByTimeAsync(0);
    expect(getFleetTurnActionMock).toHaveBeenCalledTimes(1);
    reconcileServerRows(Z_A, [saved]);
    await vi.advanceTimersByTimeAsync(5_000);
    expect(getSnapshot(Z_A).turns[0]?.artifacts).toEqual(saved.artifacts);
    expect(getFleetTurnActionMock).toHaveBeenCalledExactlyOnceWith(WS, Z_A, saved.turn_id, expect.objectContaining({aborted: true}));
    release();
  });

  it("keeps a restarted stream through a stale refresh and cancels only the reply the next refresh settles", async () => {
    vi.useRealTimers();
    const saved = row({turn_id: "restarted", actor: "steer:operator", request_json: JSON.stringify({message: "Check"}), response_text: "Done"});
    const running = row({...saved, status: "received", response_text: null});
    const other = row({...running, turn_id: "other"});
    const pending = Promise.withResolvers<unknown>();
    getFleetTurnActionMock.mockReturnValue(pending.promise);
    const release = subscribe(WS, Z_A, [running, other], () => {});
    const source = sourceAt(0);
    source.emit({kind: FRAME_KIND.RUN_RESTARTED, turn_id: saved.turn_id, fencing_token: "2"});
    source.emit({kind: FRAME_KIND.CHUNK, turn_id: saved.turn_id, fencing_token: "2", stream_seq: 0,
      stream_start: true, stream_contiguous: true, text_kind: "answer", text: "New"});
    reconcileServerRows(Z_A, [running]);
    source.emit({kind: FRAME_KIND.CHUNK, turn_id: saved.turn_id, fencing_token: "2", stream_seq: 1,
      stream_contiguous: true, text_kind: "answer", text: " draft"});
    const shown = () => getSnapshot(Z_A).turns.find(turn => turn.id === saved.turn_id);
    await vi.waitFor(() => expect(shown()?.reply).toBe("New draft"));
    for (const turnId of [saved.turn_id, other.turn_id]) source.emit({kind: FRAME_KIND.TURN_COMPLETE, turn_id: turnId, status: "processed"});
    await vi.waitFor(() => expect(getFleetTurnActionMock).toHaveBeenCalledTimes(2));
    reconcileServerRows(Z_A, [saved]);
    expect(getFleetTurnActionMock).toHaveBeenCalledWith(WS, Z_A, saved.turn_id, expect.objectContaining({aborted: true}));
    expect(getFleetTurnActionMock).toHaveBeenCalledWith(WS, Z_A, other.turn_id, expect.objectContaining({aborted: false}));
    pending.resolve({ok: false, status: 404});
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns.find(turn => turn.id === other.turn_id)?.replyRecovering).toBe(false));
    expect(shown()?.reply).toBe("Done");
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

  it("hydrates a live task report from its saved request after an empty final reply", async () => {
    const taskId = "0199a801-1000-7000-8000-000000000008";
    const actor = `durable_task_report:${taskId}`;
    const turnId = "task-report-turn";
    const request = JSON.stringify({kind: "durable_task_report", durable_task_id: taskId,
      title: "Verify the release", state: "done", summary: "**Release verified.**"});
    const saved = row({turn_id: turnId, actor, event_type: "chat", request_json: request, response_text: ""});
    getFleetTurnActionMock.mockResolvedValueOnce({ok: true, data: saved});
    const release = subscribe(WS, Z_A, [], () => {});
    sourceAt(0).emit({kind: FRAME_KIND.TURN_COMPLETE, turn_id: turnId, actor, event_type: saved.event_type,
      created_at: saved.created_at, status: "processed", final_reply: ""});
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns[0]).toMatchObject({
      text: "Verify the release · Done", custom: {requestJson: request},
    }));
    expect(getFleetTurnActionMock).toHaveBeenCalledTimes(1);
    release();
  });

  it("checks the saved gate response when backfill already has some reply text", async () => {
    const parent = "0199a801-1000-7000-8000-000000000008";
    const actor = `continuation:${parent}`;
    const turnId = "backfilled-response";
    const listed = row({turn_id: turnId, actor, event_type: "continuation", response_text: "Partial reply"});
    const entry = createEntry(WS, [listed]);
    const request = JSON.stringify({message: "Use ISO dates.", asked_turn_id: parent});
    const read = vi.fn<TurnDetailReader>().mockResolvedValue({ok: true, data: {...listed, request_json: request, response_text: "Completed reply"}});
    let turns = entry.snapshot.turns;
    const apply = (next: (prev: FleetTurn[]) => FleetTurn[]) => {turns = next(turns);};
    readMissingBodies(entry, Z_A, turnId, apply, () => true, read);
    await vi.waitFor(() => expect(turns[0]).toMatchObject({reply: "Completed reply", custom: {requestJson: request}}));
    expect(read).toHaveBeenCalledTimes(1);
    entry.savedReads.abort();
  });
});

describe("delivery and saved replies across a connection gap", () => {
  setupBackfillTests();

  it("keeps a held completion's fleet status and approval count when history supplies the reply", async () => {
    const saved = row({turn_id: "evt_held", actor: "steer:operator", request_json: JSON.stringify({message: "Check"}), response_text: "Done"});
    fetchSpy.mockResolvedValueOnce(pageWith([saved]));
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    const temp = appendOptimistic(Z_A, "Check", "steer:pending", saved.actor);
    const turnId = saved.turn_id;
    source.emit({kind: FRAME_KIND.TURN_RECEIVED, turn_id: turnId, actor: saved.actor});
    source.emit({kind: FRAME_KIND.CHUNK, turn_id: turnId, text: "Draft", text_kind: "answer"});
    source.emit({kind: FRAME_KIND.TURN_COMPLETE, turn_id: turnId, status: "processed", fleet_status: "active", pending_approvals: 2});
    expect(getSnapshot(Z_A).turns).toMatchObject([{id: temp}]);
    source.emit({kind: FRAME_KIND.CATCHING_UP, dropped: 1});
    await flushBackfill();
    reconcileOptimistic(Z_A, temp, turnId, false);
    expect(getSnapshot(Z_A).turns).toMatchObject([{id: turnId, reply: "Done"}]);
    expect(getSnapshot(Z_A).fleet).toEqual({status: "active", pendingApprovals: 2});
    expect(getFleetTurnActionMock).not.toHaveBeenCalled();
    release();
  });

  it("keeps the newest gate count when a refused send releases another tab's reply", async () => {
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    const actor = "steer:operator";
    const temp = appendOptimistic(Z_A, "Rejected", "steer:pending", actor);
    const turnId = "evt_elsewhere";
    source.emit({kind: FRAME_KIND.TURN_RECEIVED, turn_id: turnId, actor});
    source.emit({kind: FRAME_KIND.GATE_OPENED, turn_id: turnId, gate_id: "gate", pending_approvals: 1});
    expect(getSnapshot(Z_A).fleet.pendingApprovals).toBe(1);
    source.emit({kind: FRAME_KIND.TURN_COMPLETE, turn_id: turnId, status: "processed", final_reply: "Other tab", pending_approvals: 2});
    source.emit({kind: FRAME_KIND.GATE_OPENED, turn_id: "evt_other", gate_id: "next", pending_approvals: 3});
    discardOptimistic(Z_A, temp);
    await flushBackfill();
    expect(getSnapshot(Z_A).turns).toMatchObject([{id: turnId, reply: "Other tab"}]);
    expect(getSnapshot(Z_A).fleet.pendingApprovals).toBe(3);
    expect(getSnapshot(Z_A).approvalsSeq).toBe(2);
    release();
  });

  it("does not let the decoder finish overwrite a newer gate", async () => {
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    const turnId = "evt_first";
    source.emit({kind: FRAME_KIND.CHUNK, turn_id: turnId, text_kind: "answer", text: "Draft"});
    source.emit({kind: FRAME_KIND.TURN_COMPLETE, turn_id: turnId, status: "processed", final_reply: "Done", fleet_status: "active", pending_approvals: 1});
    source.emit({kind: FRAME_KIND.GATE_OPENED, turn_id: "evt_next", gate_id: "next", pending_approvals: 2});
    await flushBackfill();
    expect(getSnapshot(Z_A).fleet).toEqual({status: "active", pendingApprovals: 2});
    expect(getSnapshot(Z_A).turns).toMatchObject([{id: turnId, reply: "Done"}]);
    release();
  });

  it.each(["before", "after"])("keeps an admitted send when a queued 404 arrives %s the runner starts", async order => {
    const pending = Promise.withResolvers<unknown>();
    const id = "evt_queued";
    const message = "deploy";
    const actor = "steer:pending";
    getFleetTurnActionMock.mockReturnValueOnce(pending.promise);
    const release = subscribe(WS, Z_A, [], () => {});
    const source = sourceAt(0);
    const temp = appendOptimistic(Z_A, message, actor);
    reconcileOptimistic(Z_A, temp, id, false);
    source.emit({kind: FRAME_KIND.TURN_ADMITTED, turn_id: id, actor, message});
    const heartbeat = setInterval(() => source.heartbeat(), 15_000);
    try {
      await vi.advanceTimersByTimeAsync(REPLY_STALL_MS);
    } finally {
      clearInterval(heartbeat);
    }
    expect(getFleetTurnActionMock).toHaveBeenCalledTimes(1);
    const start = () => source.emit({kind: FRAME_KIND.TURN_RECEIVED, turn_id: id, actor});
    if (order === "after") start();
    pending.resolve({ok: false, error: "not found", status: 404});
    await vi.advanceTimersByTimeAsync(0);
    expect(getSnapshot(Z_A).turns.find(turn => turn.id === id)?.status).toBe("received");
    if (order === "before") start();
    source.emit({kind: FRAME_KIND.CHUNK, turn_id: id, text: "Done.", text_kind: "answer", stream_start: true, stream_contiguous: true, stream_seq: 0});
    await vi.waitFor(() => expect(getSnapshot(Z_A).turns.find(turn => turn.id === id)?.reply).toBe("Done."));
    release();
  });

  it.each(["draft", "pending read"])("keeps a full saved reply when a gap interrupts a %s and detail is gone", async phase => {
    const answer = "[Report](/workspace/report.csv)";
    const artifacts = [{id: "0199a801-1000-7000-8000-0000000000f3", reference: "/workspace/report.csv", available: true, sha256: "0".repeat(64), size_bytes: 5}];
    const saved = row({turn_id: "evt_gap", actor: "steer:operator", request_json: JSON.stringify({message: "Check"}),
      response_text: answer, artifacts});
    const pending = Promise.withResolvers<unknown>();
    getFleetTurnActionMock.mockReturnValue(pending.promise);
    fetchSpy.mockResolvedValueOnce(pageWith([saved]));
    const release = subscribe(WS, Z_A, [row({...saved, status: "received", response_text: null, artifacts: undefined})], () => {});
    const source = sourceAt(0);
    if (phase === "draft") {
      source.emit({kind: FRAME_KIND.CHUNK, turn_id: saved.turn_id, text: "Draft", text_kind: "answer", stream_start: true, stream_contiguous: true, stream_seq: 0});
    } else {
      source.emit({kind: FRAME_KIND.TURN_COMPLETE, turn_id: saved.turn_id, status: "processed"});
      expect(getFleetTurnActionMock).toHaveBeenCalledTimes(1);
    }
    source.emit({kind: FRAME_KIND.CATCHING_UP, dropped: 1});
    await flushBackfill();
    source.emit({kind: FRAME_KIND.TURN_COMPLETE, turn_id: saved.turn_id, status: "processed", pending_approvals: 2});
    expect(getSnapshot(Z_A).fleet.pendingApprovals).toBe(2);
    pending.resolve({ok: false, status: 404});
    source.emit({kind: FRAME_KIND.CHUNK, turn_id: saved.turn_id, text: "Late", text_kind: "answer", stream_contiguous: true, stream_seq: 1});
    await vi.advanceTimersByTimeAsync(0);
    expect(getSnapshot(Z_A).turns[0]).toMatchObject({status: "processed", text: "Check", reply: answer, artifacts});
    expect(getSnapshot(Z_A).turns[0]?.replyRecovering).toBeFalsy();
    if (phase === "draft") expect(getFleetTurnActionMock).not.toHaveBeenCalled();
    else expect(getFleetTurnActionMock).toHaveBeenCalledExactlyOnceWith(WS, Z_A, saved.turn_id, expect.objectContaining({aborted: true}));
    release();
  });

  it.each([{response_text: " "}, {tool_calls: undefined}, {tool_calls: {}}, {request_json: "bad"}])(
    "recovers a late subscriber from incomplete history %j when the completion frame is missed", async partial => {
    getFleetTurnActionMock.mockResolvedValue({ ok: true, data: row({ turn_id: "evt_late_gap", response_text: "History answer" }) });
    const incomplete = {...row({turn_id: "evt_late_gap", created_at: new Date(MISSED_AT_MS).toISOString(),
      request_json: JSON.stringify({message: "check"})}), ...partial};
    fetchSpy.mockResolvedValueOnce(pageWith([incomplete]));
    const release = subscribe(WS, Z_A, [row({ turn_id: "evt_seed", created_at: new Date(SEED_AT_MS).toISOString() })], () => {});
    sourceAt(0).emit({ text_kind: "answer", kind: FRAME_KIND.CHUNK, turn_id: "evt_late_gap", text: "PRIVATE mid-tool", stream_start: false });
    reconnect();
    await flushBackfill();
    expect(getSnapshot(Z_A).turns.find((turn) => turn.id === "evt_late_gap")?.reply).toBe("History answer");
    expect(JSON.stringify(getSnapshot(Z_A))).not.toContain("PRIVATE");
    release();
  });
});
