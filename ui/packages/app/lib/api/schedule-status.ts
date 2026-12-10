import type { Schedule } from "./schedule-types";
import { SCHEDULE_RUN_STATE } from "./schedule-types";

export function nextFleetWakeup(schedules: readonly Schedule[]): string | null {
  let next: string | null = null;
  for (const schedule of schedules) {
    const instant = schedule.next_run_at;
    if (schedule.status !== "active" || schedule.run_state !== SCHEDULE_RUN_STATE.scheduled || !instant) continue;
    if (!next || Date.parse(instant) < Date.parse(next)) next = instant;
  }
  return next;
}

/** Human-readable schedule state. */
export function scheduleStateText(schedule: Pick<Schedule, "status">): string {
  switch (schedule.status) {
    case "active": return "Active";
    case "paused": return "Paused";
    case "deleting": return "Removal requested";
    case "removed": return "Removed";
    case "expired": return "Expired without firing";
    default: return "Status unavailable";
  }
}
