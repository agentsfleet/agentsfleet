import type { DurableTaskSummary } from "@/lib/api/tasks";
import type { FleetTurn } from "@/lib/streaming/fleet-stream-row";

export type DurableTaskReference = {kind: "current"; id: string; resourceVersion: number} | {kind: "historical"; id: string};
export function currentDurableTaskRef(task: DurableTaskSummary): DurableTaskReference {
  return {kind: "current", id: task.id, resourceVersion: task.resource_version};
}

/** A native turn binding or saved activity identifies completed work. */
export function recentDurableTaskIds(turns: readonly FleetTurn[], current: readonly DurableTaskSummary[]): string[] {
  const live = new Set(current.map(task => task.id));
  const ids = new Set<string>();
  for (const turn of turns) {
    const recorded = (turn.durableTaskActivity?.items ?? []).map(item => item.progress.durable_task_id);
    for (const id of [turn.durableTaskId, ...recorded]) {
      if (!id || live.has(id)) continue;
      ids.delete(id);
      ids.add(id);
    }
  }
  return [...ids].reverse();
}
