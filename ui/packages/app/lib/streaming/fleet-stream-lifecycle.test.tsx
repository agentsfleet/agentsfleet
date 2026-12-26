import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { GET as getSubagentsProxy } from "@/app/live/v1/workspaces/[workspaceId]/fleets/[fleetId]/subagents/route";
import { FleetLifecycleCards } from "@/components/domain/activity/tools/FleetLifecycleCards";
import { listFleetSubagents, type LiveFrame, type SubagentSummary } from "@/lib/api/turns";
import { FRAME_KIND, fleetSubagentsUrl } from "@/lib/api/turns-types";
import { applyLiveFrame, mergeBackfill } from "./fleet-stream-frames";
import { mergeLifecycleCards, type FleetProcessCard } from "./fleet-stream-lifecycle";
import { evt, row } from "@/tests/helpers/fleet-stream-fixtures";

vi.mock("@/lib/api/client", () => ({
  request: vi.fn(async (path: string) => path.endsWith("?starting_after=next")
    ? { items: [{ role: "older" }], total: null, next_cursor: null }
    : { items: [{ role: "newer" }], total: null, next_cursor: "next" }),
}));

vi.mock("@/lib/api/live-json-proxy", () => ({
  proxyJsonGet: vi.fn(async (_req: Request, segments: readonly string[], forwarded: readonly string[]) =>
    new Response(JSON.stringify({ segments, forwarded }), { status: 200 }),
  ),
}));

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

    // 2. Reconnect backfill delivers terminal turn row + duplicate childA + new childB + duplicate process 7.
    const backfilled = mergeBackfill(turns, [
      row({ turn_id: turnId, status: "processed", response_text: "All done" }),
    ]);
    expect(backfilled[0]?.subagents).toHaveLength(1);
    expect(backfilled[0]?.processes).toHaveLength(2);

    const restSubagents: SubagentSummary[] = [
      {
        conversation_id: childA,
        parent_lane_id: parentLaneId,
        role: "Refactor A",
        workspace_mode: "share",
        status: "completed",
        created_at: "2026-12-08T10:00:00Z",
        updated_at: "2026-12-08T10:01:00Z",
      },
      {
        conversation_id: childB,
        parent_lane_id: parentLaneId,
        role: "Verifier B",
        workspace_mode: "inherit",
        status: "running",
        created_at: "2026-12-08T10:00:05Z",
        updated_at: "2026-12-08T10:00:10Z",
      },
    ];
    const dupProcess: FleetProcessCard = {
      processId: "7",
      parentLaneId,
      command: "cargo test",
      daemon: false,
      role: "root",
      workspaceMode: "root",
      status: "exited",
      exitCode: 0,
      elapsedMs: 420,
    };

    // Unknown turnId returns unchanged array.
    expect(mergeLifecycleCards(backfilled, "missing", { subagents: restSubagents })).toBe(backfilled);

    const reconciled = mergeLifecycleCards(backfilled, turnId, {
      subagents: restSubagents,
      processes: [dupProcess],
    });
    expect(reconciled[0]?.subagents).toHaveLength(2);
    expect(reconciled[0]?.subagents?.map((s) => s.childLaneId)).toEqual([childA, childB]);
    expect(reconciled[0]?.processes).toHaveLength(2);

    // Repeating identical backfill is strictly idempotent (same array reference).
    expect(
      mergeLifecycleCards(reconciled, turnId, {
        subagents: restSubagents,
        processes: [dupProcess],
      }),
    ).toBe(reconciled);
    expect(mergeLifecycleCards(reconciled, turnId, {})).toBe(reconciled);

    // Backfill on a turn with no prior subagents/processes initializes cleanly.
    const freshTurn = [evt({ id: "t-fresh", status: "received" })];
    const populated = mergeLifecycleCards(freshTurn, "t-fresh", { subagents: [restSubagents[0]!] });
    expect(populated[0]?.subagents).toHaveLength(1);
    expect(populated[0]?.processes).toBeUndefined();
    const onlyProc = mergeLifecycleCards(freshTurn, "t-fresh", { processes: [dupProcess] });
    expect(onlyProc[0]?.subagents).toBeUndefined();
    expect(onlyProc[0]?.processes).toHaveLength(1);

    // Render FleetLifecycleCards component: empty renders null, populated renders cards cleanly.
    const { container, rerender } = render(<FleetLifecycleCards />);
    expect(container.firstChild).toBeNull();

    rerender(<FleetLifecycleCards subagents={reconciled[0]?.subagents} processes={reconciled[0]?.processes} />);
    expect(screen.getByText("Refactor A")).toBeTruthy();
    expect(screen.getByText("Verifier B")).toBeTruthy();
    expect(screen.getByText("cargo test")).toBeTruthy();
    expect(screen.getByText("Process 8")).toBeTruthy();
    expect(screen.getByText("daemon")).toBeTruthy();
    expect(screen.getByText("(exit 0)")).toBeTruthy();

    // Render subagents-only and processes-only branches too.
    rerender(<FleetLifecycleCards subagents={reconciled[0]?.subagents} />);
    expect(screen.queryByLabelText("Background processes")).toBeNull();
    rerender(<FleetLifecycleCards processes={reconciled[0]?.processes} />);
    expect(screen.queryByLabelText("Subagents")).toBeNull();
  });

  it("builds the subagents URL, reads every page of the list, and proxies GET with its cursor", async () => {
    expect(fleetSubagentsUrl("ws/1", "fl/2")).toBe("/live/v1/workspaces/ws%2F1/fleets/fl%2F2/subagents");
    const listRes = await listFleetSubagents("ws-1", "fl-1", "tok");
    expect(listRes.map((row) => row.role)).toEqual(["newer", "older"]);

    const proxyRes = await getSubagentsProxy(new Request("https://app.test/live"), {
      params: Promise.resolve({ workspaceId: "ws-1", fleetId: "fl-1" }),
    });
    expect(proxyRes.status).toBe(200);
    expect(await proxyRes.json()).toEqual({
      segments: ["workspaces", "ws-1", "fleets", "fl-1", "subagents"],
      forwarded: ["starting_after", "limit"],
    });
  });
});
