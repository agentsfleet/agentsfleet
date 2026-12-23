import { Option, Schema } from "effect";
import { isRecord, isString } from "../../lib/guards.ts";
import { isInstant } from "../../lib/instant.ts";
import { TriggerSchema, wakesOn } from "./triggers.ts";

/** Shapes returned by the daemon's timer, trigger and workspace-activity verbs. */
export const RESOURCE_TOOLS: ReadonlySet<string> = new Set([
  "schedule", "trigger_add", "trigger_list", "trigger_remove", "fleet_activity",
]);
const CANCEL = "cancel";
const instant = Schema.String.check(Schema.makeFilter(isInstant));
// Every field is one `af_wire::schedule_verb` sends: a create answers the first two, and each listed row adds its prompt.
const TimerCreatedSchema = Schema.Struct({timer_id: Schema.String, fire_at: instant});
const TimerSchema = Schema.Struct({...TimerCreatedSchema.fields, prompt: Schema.String});

export function resourceReceipt(name: string, value: unknown, args: Record<string, unknown> | undefined): string[] | undefined {
  if (value === "done") {
    if (name === "trigger_remove") return [removed("Trigger removed", args?.["trigger_id"])];
    return name === "schedule" && args?.["action"] === CANCEL ? [removed("Schedule removed", args["timer_id"])] : undefined;
  }
  if (!isRecord(value)) return undefined;
  switch (name) {
    case "schedule": return "timers" in value ? listed(value["timers"], "No schedules", timer) : timerCreated(value, args?.["prompt"]);
    case "trigger_add": return trigger(value);
    case "trigger_list": return listed(value["items"], "No triggers", trigger);
    case "fleet_activity": return listed(value["items"], args?.["fleet_id"] ? "No recent turns" : "No fleets", fleetOrTurn);
    default: return undefined;
  }
}

function removed(label: string, id: unknown): string {
  return isString(id) ? `${label} · ${id}` : label;
}

function timerCreated(value: unknown, prompt: unknown): string[] | undefined {
  const parsed = Schema.decodeUnknownOption(TimerCreatedSchema)(value);
  if (Option.isNone(parsed)) return undefined;
  const {timer_id, fire_at} = parsed.value;
  return [`Scheduled · Next run: ${fire_at}`, ...(isString(prompt) ? [prompt] : []), timer_id];
}

function timer(value: unknown): string[] | undefined {
  const parsed = Schema.decodeUnknownOption(TimerSchema)(value);
  return Option.isNone(parsed) ? undefined : timerCreated(parsed.value, parsed.value.prompt);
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
