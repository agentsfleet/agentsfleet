import type { DurableTaskDetail, DurableTaskSummary } from "@/lib/api/tasks";
import { confirmed, type DurableTaskResource } from "./use-task-read";

type Props = {task: DurableTaskSummary; resource: DurableTaskResource<DurableTaskDetail>; fallback?: string; archived?: boolean};

/** Only a current dependency can explain an outstanding wait. The full recorded goal stays readable. */
export function DurableTaskNextStep({task, resource, fallback, archived}: Props) {
  const detail = confirmed(resource);
  const dependency = detail?.dependency;
  const objective = detail?.context.objective;
  const canWait = ["ready", "running", "waiting", "blocked"].includes(task.status);
  let next = archived ? undefined : fallback;
  if (!archived && canWait && detail?.resource_version === task.resource_version && dependency?.active) {
    const checks = dependency.checks.filter(check => check.status !== "completed");
    const wait = checks.length ? `Waiting for ${checks.map(check => check.name || "recorded checks").join(", ")} on ${dependency.head.slice(0, 7)}.`
      : "Waiting for the fleet to confirm the checks.";
    next = resource.kind === "ready" ? wait : `Last confirmed: ${wait}`;
  }
  return <>
    {next ? <p className="text-label leading-label text-muted-foreground">{next}</p> : null}
    {objective?.trim() && objective.trim() !== task.title.trim() ? <div className="space-y-xs">
      <h3 className="text-label font-semibold leading-label text-text-dim">Goal</h3>
      <p className="whitespace-pre-wrap break-words">{objective}</p>
    </div> : null}
  </>;
}
