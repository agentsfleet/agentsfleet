import { beforeEach, describe, expect, it, vi } from "vitest";
import { FRAME_KIND } from "@/lib/api/turns-types";
import { getSnapshot, subscribe } from "@/tests/helpers/fleet-streams";
import { setupRegistryTests, row, sourceAt, WS, Z_A } from "@/tests/helpers/fleet-stream-registry-fixtures";
import { fleetActionsMock, getFleetTurnActionMock, resetFleetTurnAction } from "@/tests/helpers/fleet-stream-reply-action-mock";
import { createEntry } from "./fleet-stream-entry";
import { mergeBackfill } from "./fleet-stream-frames";
import { readMissingBodies } from "./fleet-stream-detail-recovery";
import { setTurnDetailReader, type TurnDetailReader } from "./fleet-stream-reply-registry";
import type { FleetTurn } from "./fleet-stream-row";

setupRegistryTests();
beforeEach(() => {
  resetFleetTurnAction();
  setTurnDetailReader(fleetActionsMock().getFleetTurnAction as TurnDetailReader);
});

describe("Saved receipts in live conversations", () => {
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
