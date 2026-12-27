import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { FleetLifecycleCards } from "@/components/domain/activity/tools/FleetLifecycleCards";
import type { LiveFrame } from "@/lib/api/turns";
import { FRAME_KIND } from "@/lib/api/turns-types";
import { applyLiveFrame, mergeBackfill } from "./fleet-stream-frames";
import { evt, row } from "@/tests/helpers/fleet-stream-fixtures";

describe("Web App subagent and process lifecycle streaming", () => {
  it("test_app_stream_folds_subagent_and_process_frames_across_backfill", () => {
    const turnId = "019a42b0-0000-7000-8000-000000000010";
    const parentLaneId = "019a42b0-0000-7000-8000-000000000001";
    const childA = "019a42b0-0000-7000-8000-000000000101";
    const childB = "019a42b0-0000-7000-8000-000000000102";

    let turns = [evt({ id: turnId, status: "received", text: "Refactor modules and run tests" })];

    // Unknown turn_id is ignored with referential stability.
    const unknownFrame: LiveFrame = {
      kind: FRAME_KIND.SUBAGENT_SPAWNED,
      turn_id: "unknown-turn",
      parent_lane_id: parentLaneId,
      child_lane_id: childA,
      role: "Ignored",
      workspace_mode: "inherit",
      status: "idle",
    };
    expect(applyLiveFrame(turns, unknownFrame)).toBe(turns);

    // 1. Live frames arrive for subagent spawn, message, process start, process exit, subagent settle.
    const spawnedA: LiveFrame = {
      kind: FRAME_KIND.SUBAGENT_SPAWNED,
      turn_id: turnId,
      parent_lane_id: parentLaneId,
      child_lane_id: childA,
      role: "Refactor A",
      workspace_mode: "share",
      status: "idle",
    };
    turns = applyLiveFrame(turns, spawnedA);
    // Exact duplicate live frame is a no-op (referential stability).
    expect(applyLiveFrame(turns, spawnedA)).toBe(turns);

    // Messaged updates status + direction in place without duplicating childA.
    turns = applyLiveFrame(turns, {
      kind: FRAME_KIND.SUBAGENT_MESSAGED,
      turn_id: turnId,
      parent_lane_id: parentLaneId,
      child_lane_id: childA,
      role: "Refactor A",
      workspace_mode: "share",
      direction: "parent_to_child",
      status: "woken",
    });
    // Fallback branches when empty strings arrive on update.
    turns = applyLiveFrame(turns, {
      kind: FRAME_KIND.SUBAGENT_SETTLED,
      turn_id: turnId,
      parent_lane_id: "",
      child_lane_id: childA,
      role: "",
      workspace_mode: "",
      status: "",
    });
    // Settled updates childA status cleanly.
    turns = applyLiveFrame(turns, {
      kind: FRAME_KIND.SUBAGENT_SETTLED,
      turn_id: turnId,
      parent_lane_id: parentLaneId,
      child_lane_id: childA,
      role: "Refactor A",
      workspace_mode: "share",
      status: "completed",
    });

    // Background process starts, duplicate is no-op, exits updating exitCode & elapsedMs in place.
    const procStart: LiveFrame = {
      kind: FRAME_KIND.PROCESS_STARTED,
      turn_id: turnId,
      parent_lane_id: parentLaneId,
      process_id: "7",
      command: "cargo test",
      daemon: false,
      role: "root",
      workspace_mode: "root",
      status: "running",
    };
    turns = applyLiveFrame(turns, procStart);
    expect(applyLiveFrame(turns, procStart)).toBe(turns);

    turns = applyLiveFrame(turns, {
      kind: FRAME_KIND.PROCESS_EXITED,
      turn_id: turnId,
      parent_lane_id: "",
      process_id: "7",
      exit_code: 0,
      exit_kind: "exited",
      elapsed_ms: 420,
      status: "exited",
    });
    // Re-applying exit without exit_code/elapsed_ms preserves existing values.
    turns = applyLiveFrame(turns, {
      kind: FRAME_KIND.PROCESS_EXITED,
      turn_id: turnId,
      parent_lane_id: parentLaneId,
      process_id: "7",
      daemon: false,
      role: "",
      workspace_mode: "",
      status: "",
    });
    // Process without command exercises optional field omission on both insert and update.
    turns = applyLiveFrame(turns, {
      kind: FRAME_KIND.PROCESS_STARTED,
      turn_id: turnId,
      parent_lane_id: parentLaneId,
      process_id: "8",
      daemon: true,
      status: "running",
    });
    turns = applyLiveFrame(turns, {
      kind: FRAME_KIND.PROCESS_EXITED,
      turn_id: turnId,
      parent_lane_id: parentLaneId,
      process_id: "8",
      daemon: true,
      status: "stopped",
    });

    expect(turns[0]?.subagents).toHaveLength(1);
    expect(turns[0]?.subagents?.[0]).toMatchObject({
      childLaneId: childA,
      role: "Refactor A",
      workspaceMode: "share",
      status: "completed",
      direction: "parent_to_child",
    });
    expect(turns[0]?.processes).toHaveLength(2);
    expect(turns[0]?.processes?.[0]).toMatchObject({
      processId: "7",
      command: "cargo test",
      status: "exited",
      exitCode: 0,
      elapsedMs: 420,
    });

    // 2. Reconnect backfill delivers terminal turn row and preserves folded subagents and processes.
    turns = applyLiveFrame(turns, {
      kind: FRAME_KIND.SUBAGENT_SPAWNED,
      turn_id: turnId,
      parent_lane_id: parentLaneId,
      child_lane_id: childB,
      role: "Verifier B",
      workspace_mode: "inherit",
      status: "running",
    });
    const backfilled = mergeBackfill(turns, [
      row({ turn_id: turnId, status: "processed", response_text: "All done" }),
    ]);
    expect(backfilled[0]?.subagents).toHaveLength(2);
    expect(backfilled[0]?.subagents?.map((s) => s.childLaneId)).toEqual([childA, childB]);
    expect(backfilled[0]?.processes).toHaveLength(2);

    // Render FleetLifecycleCards component: empty renders null, populated renders cards cleanly.
    const { container, rerender } = render(<FleetLifecycleCards />);
    expect(container.firstChild).toBeNull();

    rerender(<FleetLifecycleCards subagents={backfilled[0]?.subagents} processes={backfilled[0]?.processes} />);
    expect(screen.getByText("Refactor A")).toBeTruthy();
    expect(screen.getByText("Verifier B")).toBeTruthy();
    expect(screen.getByText("cargo test")).toBeTruthy();
    expect(screen.getByText("Process 8")).toBeTruthy();
    expect(screen.getByText("daemon")).toBeTruthy();
    expect(screen.getByText("(exit 0)")).toBeTruthy();

    // Render subagents-only and processes-only branches too.
    rerender(<FleetLifecycleCards subagents={backfilled[0]?.subagents} />);
    expect(screen.queryByLabelText("Background processes")).toBeNull();
    rerender(<FleetLifecycleCards processes={backfilled[0]?.processes} />);
    expect(screen.queryByLabelText("Subagents")).toBeNull();
  });
});
