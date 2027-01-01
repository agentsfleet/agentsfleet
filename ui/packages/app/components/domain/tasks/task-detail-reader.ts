import type { DurableTaskReference } from "./task-references";
import type { DurableTaskDetail, DurableTaskRead } from "@/lib/api/tasks";
import { readDurableTask } from "@/lib/api/tasks";
import { retryableDurableTaskRead, waitForDurableTaskRetry } from "./task-read-recovery";

type Observer = (task: DurableTaskReference, result: DurableTaskRead<DurableTaskDetail>) => void;
type Read = {task: DurableTaskReference; attempt: number};
const READERS = 3;

/** A dropped detail can recover while unrelated tasks are still loading. */
export function loadDurableTaskDetails(workspace: string, fleet: string, tasks: readonly DurableTaskReference[], signal: AbortSignal, observe: Observer): Promise<void> {
  const finished = Promise.withResolvers<void>();
  const unread = tasks.values();
  const due = new Set<Read>();
  let lastWasRetry = false;
  let active = 0;
  let waiting = 0;

  function dispatch() {
    while (!signal.aborted && active < READERS) {
      // Alternate when both queues have work so an outage cannot starve new reads.
      const fresh = lastWasRetry || !due.size ? unread.next().value : undefined;
      const next = fresh ? {task: fresh, attempt: 0} : due.values().next().value;
      if (!next) break;
      lastWasRetry = due.delete(next);
      active++;
      void read(next).catch(finished.reject);
    }
    if (!active && !waiting) finished.resolve();
  }

  async function read({task, attempt}: Read) {
    const result = owned(task, await readDurableTask(workspace, fleet, task.id, signal));
    active--;
    if (!signal.aborted) observe(task, result);
    if (!signal.aborted && retryableDurableTaskRead(result)) {
      waiting++;
      dispatch();
      await waitForDurableTaskRetry(signal, attempt);
      waiting--;
      due.add({task, attempt: attempt + 1});
    }
    dispatch();
  }

  dispatch();
  return finished.promise;
}

function owned(task: DurableTaskReference, result: DurableTaskRead<DurableTaskDetail>): DurableTaskRead<DurableTaskDetail> {
  if (result.kind === "ready" && (result.value.context.durable_task_id !== task.id || (task.kind === "current" && result.value.resource_version < task.resourceVersion))) {
    return {kind: "failed", reason: "invalid"};
  }
  return result;
}
