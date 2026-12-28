import type { Schedule, SchedulePage } from "@/lib/api/schedule-types";
import type { WorkspaceModel } from "@/lib/api/workspace-models";
import { NANOS_PER_USD } from "@/lib/types";

export const WORKSPACE = "0199a801-1000-7000-8000-000000000001";
export const FLEET_ID = "0199a801-1000-7000-8000-000000000004";
export const OPERATION_ID = "0199a801-1000-7000-8000-000000000005";
export const SCHEDULE_ID = "0199a801-1000-7000-8000-000000000008";
export const TURN_ID = "0199a801-1000-7000-8000-000000000009";
export const TRIGGER_ID = "0199a801-1000-7000-8000-00000000000a";
export const RESTRICTION_ID = "0199a801-1000-7000-8000-00000000000b";
export const REPOSITORY_ID = "0199a801-1000-7000-8000-00000000000c";
export const APP_ORIGIN = "https://app.example.test";
export const MODEL_REF = "model:runtime";
export const SCHEDULE: Schedule = {schedule_id: SCHEDULE_ID, fleet_id: FLEET_ID,
  cron: "0 9 * * *", timezone: "Asia/Kolkata", message: "Review support failures — 東京 🦉", status: "active",
  description: "At 9:00 AM (Asia/Kolkata)", run_state: "scheduled", next_run_at: "2026-11-05T03:30:00Z"};
/** One page of a paged list, as the daemon sends it. */
export const pageOf = <T>(items: T[], next_cursor: string | null = null) => ({items, total: null, next_cursor});
/** `GET F` as the daemon sends it: counters are decimal strings. */
export const FLEET_DETAIL = {id: FLEET_ID, name: "repairer", status: "active", etag: '"fleet-one"', model_ref: MODEL_REF,
  http_egress: "restricted" as const, package_domains: false, schedules: pageOf([]) as SchedulePage, triggers: [],
  access_restrictions: [], repositories: [],
  memory_access: {read: true, publish: false}, created_at: "1970-01-01T00:00:00Z", updated_at: "1970-01-01T00:00:00Z",
  events_processed: "3", budget_used_nanos: "9007199254740993", pending_approvals: 2};
export const MODEL: WorkspaceModel = {ref: MODEL_REF, label: "Runtime model", provider: "openai", model: "gpt-4o",
  context_window_tokens: 128000, max_output_tokens: 8192, eligibility: {runtime: true},
  pricing: {input_nanos_per_million: String(2.5 * NANOS_PER_USD), output_nanos_per_million: String(10 * NANOS_PER_USD), runtime_nanos_per_second: "1"}};

export const EFFORT_MODEL = {
  ...MODEL, provider: "blazeinfer", model: "deepseek-ai/deepseek-v4.1-flash-1214",
  reasoning: {levels: ["low", "high", "max"], provider_default: "high", effective_default: "max"},
} satisfies WorkspaceModel;

export function response(value: unknown, status = 200, headers?: HeadersInit): Response {
  return new Response(status === 204 ? null : JSON.stringify(value), {status, headers: {"Content-Type": "application/json", ...headers}});
}
