import { z } from "zod";

const identity = z.string().regex(/^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/u);
const count = z.int().nonnegative();
const label = z.string().min(1);
const progress = z.object({
  sequence: z.optional(count),
  activity_id: identity, durable_task_id: z.nullable(identity), source_turn_id: z.nullable(identity),
  operation: z.enum(["goal", "capture", "restore"]),
  phase: z.enum(["starting", "recorded", "unavailable", "preparing", "scanning", "uploading", "verifying", "saved", "restoring", "restored", "failed"]),
  provider: z.nullable(label), model: z.nullable(label), completed: count, total: z.nullable(count),
  bytes: z.optional(z.object({acknowledged: count, missing: count, reused: count})),
});
const record = z.object({kind: z.enum(["durable_task_decision_started", "durable_task_decision_completed", "durable_task_transfer_progress"]), progress});
const history = z.object({items: z.array(record)});
export type DurableTaskActivity = z.infer<typeof record>;
export type DurableTaskActivityHistory = z.infer<typeof history>;

export function readDurableTaskActivity(value: unknown): DurableTaskActivity | undefined {
  const parsed = record.safeParse(value);
  return parsed.success ? parsed.data : undefined;
}

export function readDurableTaskActivityHistory(value: unknown): DurableTaskActivityHistory | undefined {
  const parsed = history.safeParse(value);
  return parsed.success ? parsed.data : undefined;
}

const rank = {starting: 0, preparing: 0, scanning: 1, uploading: 2, verifying: 3, restoring: 4,
  unavailable: 5, failed: 5, recorded: 6, saved: 6, restored: 6} as const;

function activityKey(item: DurableTaskActivity): string {
  const p = item.progress;
  return `${item.kind}:${p.activity_id}:${p.operation}:${p.phase}`;
}

function activityOrder(left: DurableTaskActivity, right: DurableTaskActivity): number {
  // UUIDs identify operations; only the server observation sequence orders them.
  const a = left.progress.sequence;
  const b = right.progress.sequence;
  if (a === undefined) return b === undefined ? 0 : -1;
  return b === undefined ? 1 : a - b;
}

export function addDurableTaskActivity(previous: DurableTaskActivityHistory | undefined, next: DurableTaskActivity): DurableTaskActivityHistory {
  const items = previous?.items ?? [];
  const index = items.findIndex(item => item.kind === next.kind && item.progress.activity_id === next.progress.activity_id
    && item.progress.phase === next.progress.phase && item.progress.operation === next.progress.operation);
  const existing = items[index];
  if (previous && existing && (movesBackward(existing, next) || JSON.stringify(existing) === JSON.stringify(next))) return previous;
  const updated = index < 0 ? [...items, next] : items.map((item, at) => at === index ? next : item);
  return {items: updated.sort(activityOrder)};
}

/** Saved windows lead. Historical live tails require a shared ordering anchor. */
export function mergeDurableTaskActivity(previous: DurableTaskActivityHistory | undefined, saved: DurableTaskActivityHistory | undefined): DurableTaskActivityHistory | undefined {
  if (!saved || saved.items.length === 0) return previous ?? saved;
  if (!previous) return saved;
  const stages = new Map(saved.items.map(item => [activityKey(item), item]));
  const anchor = previous.items.findLastIndex(item => stages.has(activityKey(item)));
  let changed = false;
  for (const [index, item] of previous.items.entries()) {
    const key = activityKey(item);
    const existing = stages.get(key);
    // Disjoint unsequenced windows cannot establish which live items are newer.
    if (!existing && item.progress.sequence === undefined && (anchor < 0 || index <= anchor)) continue;
    if (existing && movesBackward(existing, item)) continue;
    stages.set(key, item);
    changed = true;
  }
  if (!changed) return saved;
  // Equal observations kept the live object, so an unchanged history can reuse its array.
  const items = [...stages.values()].sort(activityOrder);
  return items.length === previous.items.length && items.every((item, index) => item === previous.items[index]) ? previous : {items};
}

/** One compact current state per operation; details retain every public stage. */
export function latestDurableTaskActivity(history: DurableTaskActivityHistory): DurableTaskActivity[] {
  const latest = new Map<string, DurableTaskActivity>();
  for (const item of history.items) {
    const key = `${item.progress.activity_id}:${item.progress.operation}`;
    const previous = latest.get(key);
    if (!previous || rank[item.progress.phase] >= rank[previous.progress.phase]) {
      latest.delete(key);
      latest.set(key, item);
    }
  }
  return [...latest.values()];
}

const labels = {
  starting: "Assessing", recorded: "Assessment recorded", unavailable: "Assessment unavailable",
  preparing: "Preparing recovery files", scanning: "Scanning frozen recovery files", uploading: "Saving encrypted files", verifying: "Verifying recovery data",
  saved: "Recovery point saved", restoring: "Restoring saved progress", restored: "Saved progress restored", failed: "Recovery interrupted",
} as const;

export function durableTaskActivityLabel(item: DurableTaskActivity): string {
  const p = item.progress;
  const purpose = p.operation === "goal" ? "goal progress" : "";
  return `${labels[p.phase]}${purpose ? ` · ${purpose}` : ""}${p.model ? ` · ${p.provider ?? ""} / ${p.model}` : ""}`;
}

/** A delayed frame or a saved snapshot cannot move confirmed counters backward. */
function movesBackward(existing: DurableTaskActivity, next: DurableTaskActivity): boolean {
  const a = existing.progress;
  const b = next.progress;
  return (a.sequence !== undefined && (b.sequence === undefined || a.sequence > b.sequence))
    || a.completed > b.completed
    || (a.bytes?.acknowledged ?? 0) > (b.bytes?.acknowledged ?? 0)
    || (a.bytes?.reused ?? 0) > (b.bytes?.reused ?? 0);
}
