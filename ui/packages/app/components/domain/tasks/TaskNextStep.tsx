import type { DurableTaskDetail } from "@/lib/api/tasks";

/** Explain only a recorded dependency; task status alone cannot name the next action. */
export function DurableTaskNextStep({detail}: {detail: DurableTaskDetail}) {
  const dependency = detail.dependency;
  const outstanding = dependency?.checks.filter(check => check.status !== "completed") ?? [];
  const objective = detail.context.objective.trim();
  const hasGoal = objective.length > 0 && objective !== detail.title.trim();
  if (!hasGoal && !dependency?.active) return null;
  return <div className="space-y-xs">
    {hasGoal ? <>
      <h3 className="text-label font-semibold leading-label text-text-dim">Goal</h3>
      <p className="whitespace-pre-wrap break-words">{detail.context.objective}</p>
    </> : null}
    {dependency?.active ? <p className="text-eyebrow text-muted-foreground">{
      outstanding.length ? `Waiting for ${outstanding.map(check => check.name).join(", ")}.`
        : "Waiting for the fleet to confirm the checks."}</p> : null}
  </div>;
}
