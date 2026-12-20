import type { LiveFrame, SubagentSummary } from "@/lib/api/turns";
import { FRAME_KIND } from "@/lib/api/turns-types";
import type { FleetTurn } from "./fleet-stream-row";
import { startWaiting } from "./fleet-stream-admitted";

export type FleetSubagentCard = {
  childLaneId: string;
  parentLaneId: string;
  role: string;
  workspaceMode: string;
  status: string;
  direction?: string;
};

export type FleetProcessCard = {
  processId: string;
  parentLaneId: string;
  command?: string;
  daemon: boolean;
  role: string;
  workspaceMode: string;
  status: string;
  exitCode?: number;
  elapsedMs?: number;
};

export type LifecycleFrame = Extract<
  LiveFrame,
  | { kind: typeof FRAME_KIND.SUBAGENT_SPAWNED }
  | { kind: typeof FRAME_KIND.SUBAGENT_MESSAGED }
  | { kind: typeof FRAME_KIND.SUBAGENT_SETTLED }
  | { kind: typeof FRAME_KIND.PROCESS_STARTED }
  | { kind: typeof FRAME_KIND.PROCESS_EXITED }
>;

function sameSubagent(a: FleetSubagentCard, b: FleetSubagentCard): boolean {
  return (
    a.childLaneId === b.childLaneId &&
    a.parentLaneId === b.parentLaneId &&
    a.role === b.role &&
    a.workspaceMode === b.workspaceMode &&
    a.status === b.status &&
    a.direction === b.direction
  );
}

function sameProcess(a: FleetProcessCard, b: FleetProcessCard): boolean {
  return (
    a.processId === b.processId &&
    a.parentLaneId === b.parentLaneId &&
    a.command === b.command &&
    a.daemon === b.daemon &&
    a.role === b.role &&
    a.workspaceMode === b.workspaceMode &&
    a.status === b.status &&
    a.exitCode === b.exitCode &&
    a.elapsedMs === b.elapsedMs
  );
}

function upsertSubagent(
  existing: readonly FleetSubagentCard[] | undefined,
  next: FleetSubagentCard,
): FleetSubagentCard[] | undefined {
  const list = existing ?? [];
  const index = list.findIndex((item) => item.childLaneId === next.childLaneId);
  const current = list[index];
  if (current === undefined) return [...list, next];
  const merged: FleetSubagentCard = {
    childLaneId: current.childLaneId,
    parentLaneId: next.parentLaneId || current.parentLaneId,
    role: next.role || current.role,
    workspaceMode: next.workspaceMode || current.workspaceMode,
    status: next.status || current.status,
    ...(next.direction !== undefined
      ? { direction: next.direction }
      : current.direction !== undefined
        ? { direction: current.direction }
        : {}),
  };
  if (sameSubagent(current, merged)) return existing as FleetSubagentCard[];
  const updated = [...list];
  updated[index] = merged;
  return updated;
}

function upsertProcess(
  existing: readonly FleetProcessCard[] | undefined,
  next: FleetProcessCard,
): FleetProcessCard[] | undefined {
  const list = existing ?? [];
  const index = list.findIndex((item) => item.processId === next.processId);
  const current = list[index];
  if (current === undefined) return [...list, next];
  const merged: FleetProcessCard = {
    processId: current.processId,
    parentLaneId: next.parentLaneId || current.parentLaneId,
    ...(next.command !== undefined
      ? { command: next.command }
      : current.command !== undefined
        ? { command: current.command }
        : {}),
    daemon: next.daemon,
    role: next.role || current.role,
    workspaceMode: next.workspaceMode || current.workspaceMode,
    status: next.status || current.status,
    ...(next.exitCode !== undefined
      ? { exitCode: next.exitCode }
      : current.exitCode !== undefined
        ? { exitCode: current.exitCode }
        : {}),
    ...(next.elapsedMs !== undefined
      ? { elapsedMs: next.elapsedMs }
      : current.elapsedMs !== undefined
        ? { elapsedMs: current.elapsedMs }
        : {}),
  };
  if (sameProcess(current, merged)) return existing as FleetProcessCard[];
  const updated = [...list];
  updated[index] = merged;
  return updated;
}

/** Folds a subagent or background process live frame onto its owning turn idempotently. */
export function applyLifecycleFrame(prev: FleetTurn[], frame: LifecycleFrame): FleetTurn[] {
  const index = prev.findIndex((turn) => turn.id === frame.turn_id);
  const existing = prev[index];
  if (existing === undefined) return prev;
  if (frame.kind === FRAME_KIND.PROCESS_STARTED || frame.kind === FRAME_KIND.PROCESS_EXITED) {
    const card: FleetProcessCard = {
      processId: frame.process_id,
      parentLaneId: frame.parent_lane_id,
      ...(frame.kind === FRAME_KIND.PROCESS_STARTED && frame.command !== undefined
        ? { command: frame.command }
        : {}),
      daemon: frame.daemon ?? false,
      role: frame.role ?? "root",
      workspaceMode: frame.workspace_mode ?? "root",
      status: frame.status,
      ...(frame.kind === FRAME_KIND.PROCESS_EXITED && frame.exit_code !== undefined
        ? { exitCode: frame.exit_code }
        : {}),
      ...(frame.kind === FRAME_KIND.PROCESS_EXITED && frame.elapsed_ms !== undefined
        ? { elapsedMs: frame.elapsed_ms }
        : {}),
    };
    const processes = upsertProcess(existing.processes, card);
    if (processes === existing.processes) return prev;
    const updated = [...prev];
    updated[index] = { ...startWaiting(existing), processes, awaitingActivity: undefined };
    return updated;
  }
  const card: FleetSubagentCard = {
    childLaneId: frame.child_lane_id,
    parentLaneId: frame.parent_lane_id,
    role: frame.role,
    workspaceMode: frame.workspace_mode,
    status: frame.status,
    ...(frame.kind === FRAME_KIND.SUBAGENT_MESSAGED && frame.direction !== undefined
      ? { direction: frame.direction }
      : {}),
  };
  const subagents = upsertSubagent(existing.subagents, card);
  if (subagents === existing.subagents) return prev;
  const updated = [...prev];
  updated[index] = { ...startWaiting(existing), subagents, awaitingActivity: undefined };
  return updated;
}

/** Converts REST `/subagents` summaries into deduplicable stream cards. */
export function subagentRowsToCards(rows: readonly SubagentSummary[]): FleetSubagentCard[] {
  return rows.map((row) => ({
    childLaneId: row.conversation_id,
    parentLaneId: row.parent_lane_id,
    role: row.role,
    workspaceMode: row.workspace_mode,
    status: row.status,
  }));
}

/** Merges reconnect backfill subagent and process cards idempotently without duplicating entries. */
export function mergeLifecycleCards(
  prev: FleetTurn[],
  turnId: string,
  backfill: {
    subagents?: readonly SubagentSummary[];
    processes?: readonly FleetProcessCard[];
  },
): FleetTurn[] {
  const index = prev.findIndex((turn) => turn.id === turnId);
  const existing = prev[index];
  if (existing === undefined) return prev;
  let subagents = existing.subagents;
  for (const card of subagentRowsToCards(backfill.subagents ?? [])) {
    subagents = upsertSubagent(subagents, card);
  }
  let processes = existing.processes;
  for (const card of backfill.processes ?? []) {
    processes = upsertProcess(processes, card);
  }
  if (subagents === existing.subagents && processes === existing.processes) return prev;
  const updated = [...prev];
  updated[index] = {
    ...existing,
    ...(subagents === undefined ? {} : { subagents }),
    ...(processes === undefined ? {} : { processes }),
  };
  return updated;
}
