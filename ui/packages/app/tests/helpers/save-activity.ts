import type { TurnDetail } from "@/lib/api/turns";
import { FLEET_ACTIVITY } from "@/lib/turns/fleet-activity";
import { SCHEDULE_TURN } from "./schedule-activity";

export const TURN_REFUSAL = {
  kind: "save_refused_for_size", scope: "turn", new_bytes: 19_327_352_832,
  ceiling_bytes: 17_179_869_184, first_refused_at: "2026-11-30T06:30:00Z",
} as const;

export const TURN_WARNING = "This fleet's latest changes (18 GiB) are larger than one save can hold (16 GiB). It keeps working, but these changes won't survive a host failure until they shrink.";

export function saveActivityRow(sequence: number, activity: object): TurnDetail {
  const instant = new Date(Date.parse(TURN_REFUSAL.first_refused_at) + sequence * 1000).toISOString();
  return {...SCHEDULE_TURN, turn_id: `0199a801-1000-7000-8000-${String(sequence).padStart(12, "0")}`,
    actor: "system", event_type: FLEET_ACTIVITY.type, status: FLEET_ACTIVITY.status,
    created_at: instant, updated_at: instant, request_json: JSON.stringify(activity)};
}
