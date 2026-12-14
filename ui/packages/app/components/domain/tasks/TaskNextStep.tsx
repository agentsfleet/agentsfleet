import type { DurableTaskDetail, DurableTaskSummary } from "@/lib/api/tasks";
import { confirmed, type DurableTaskResource } from "./use-task-read";

type Props = {task: Pick<DurableTaskSummary, "status" | "resource_version">; resource: DurableTaskResource<DurableTaskDetail>; archived?: boolean; tracking?: boolean};

/** A previous snapshot can explain a wait, but only a current one can show activity. */
export function trackingChecks(task: Props["task"], resource: Props["resource"]) {
  return resource.kind === "ready" && resource.value.resource_version === task.resource_version
    && ["waiting", "running", "ready"].includes(task.status) && resource.value.dependency?.active === true;
}

const GUIDANCE: Partial<Record<DurableTaskSummary["status"], string>> = {
  blocked: "Check the conversation for what’s needed.",
};

/** Only a current dependency can explain an outstanding wait. The full recorded goal stays readable. */
export function DurableTaskNextStep({task, resource, archived, tracking}: Props) {
  const detail = confirmed(resource);
  const dependency = detail?.dependency;
  const canWait = ["ready", "running", "waiting", "blocked"].includes(task.status);
  let next = archived ? undefined : GUIDANCE[task.status];
  if (!archived && canWait && detail?.resource_version === task.resource_version && dependency?.active) {
    const checks = dependency.checks.filter(check => check.status !== "completed");
    const wait = checks.length ? `Waiting for ${checks.map(check => check.name || "recorded checks").join(", ")} on ${dependency.head.slice(0, 7)}.`
      : "Waiting for the fleet to confirm the checks.";
    next = resource.kind === "ready" ? wait : `Last confirmed: ${wait}`;
  }
  return next ? <p data-chat-loading={tracking} className="text-label leading-label text-muted-foreground">{next}</p> : null;
}
