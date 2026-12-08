import { Option, Schema } from "effect";
import { isRecord, isString } from "../../lib/guards.ts";
import { ScheduleSchema, scheduleSummary } from "../schedule/read.ts";
import { TriggerSchema, wakesOn } from "./triggers.ts";

/** Shapes returned by the daemon's schedule, trigger and workspace-activity verbs. */
export const RESOURCE_TOOLS: ReadonlySet<string> = new Set([
  "schedule", "cron_add", "cron_update", "cron_remove", "cron_list", "cron_run", "cron_runs",
  "trigger_add", "trigger_list", "trigger_remove", "fleet_activity",
]);

export function resourceReceipt(name: string, value: unknown, args: Record<string, unknown> | undefined): string[] | undefined {
  if ((name === "cron_remove" || name === "trigger_remove") && value === "done") {
    const trigger = name === "trigger_remove";
    const id = args?.[trigger ? "trigger_id" : "schedule_id"];
    return [[trigger ? "Trigger removed" : "Schedule removed", isString(id) ? id : undefined].filter(Boolean).join(" · ")];
  }
  if (!isRecord(value)) return undefined;
  switch (name) {
    case "cron_list": return listed(value["schedules"], "No schedules", schedule);
    case "cron_run": return isString(value["turn_id"]) ? [`Queued schedule run · ${value["turn_id"]}`] : undefined;
    case "cron_runs": return listed(value["items"], "No schedule runs", turn);
    case "trigger_add": return trigger(value);
    case "trigger_list": return listed(value["items"], "No triggers", trigger);
    case "fleet_activity": return listed(value["items"], args?.["fleet_id"] ? "No recent turns" : "No fleets", fleetOrTurn);
    default: return schedule(value);
  }
}

function schedule(value: unknown): string[] | undefined {
  const parsed = Schema.decodeUnknownOption(ScheduleSchema)(value);
  if (Option.isNone(parsed)) return undefined;
  const row = parsed.value;
  return [scheduleSummary(row), row.message, row.schedule_id, ...(row.last_error ? [row.last_error] : [])];
}

function trigger(value: unknown): string[] | undefined {
  const parsed = Schema.decodeUnknownOption(TriggerSchema)(value);
  if (Option.isNone(parsed)) return undefined;
  const row = parsed.value;
  return [[row.kind, row.source, wakesOn(row), row.id].join(" · ")];
}

function turn(value: unknown): string[] | undefined {
  if (!isRecord(value) || !isString(value["turn_id"]) || !isString(value["status"])) return undefined;
  return [[value["turn_id"], value["status"], value["created_at"]].filter(isString).join(" · "),
    ...[value["request_excerpt"], value["response_excerpt"], value["failure_label"]].filter(isString)];
}

function fleetOrTurn(value: unknown): string[] | undefined {
  if (isRecord(value) && isString(value["name"]) && isString(value["fleet_id"]) && isString(value["status"]))
    return [[value["name"], value["status"], value["fleet_id"]].join(" · ")];
  return turn(value);
}

/** Only replace a page when every item can be described. */
function listed(items: unknown, empty: string, describe: (item: unknown) => string[] | undefined): string[] | undefined {
  if (!Array.isArray(items)) return undefined;
  if (items.length === 0) return [empty];
  const rows: string[] = [];
  for (const item of items) {
    const row = describe(item);
    if (!row) return undefined;
    rows.push(...row);
  }
  return rows;
}
