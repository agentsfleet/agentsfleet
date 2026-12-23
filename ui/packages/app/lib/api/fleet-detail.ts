import { z } from "zod";
import { Instant } from "./decode";
import { nanosSchema } from "./nanos";
import { ScheduleSchema } from "./schedule-types";

/** A fleet's network: new fleets start public. */
export const HTTP_EGRESS = {restricted: "restricted", public: "public"} as const;
/** `afd_api_wire::access::namespace`: vault shares apps and secrets; MCP servers use `mcp`. */
export const ACCESS_NAMESPACE = {vault: "vault", mcp: "mcp"} as const;
/** `afd_api_wire::access::resource_type`: workspace resource categories. */
export const ACCESS_RESOURCE_TYPE = {app: "app", secret: "secret", mcp: "mcp"} as const;
/** `afd_api_wire::access::status`: effective per-fleet state for a workspace resource. */
export const ACCESS_STATUS = {allowed: "allowed", restricted: "restricted"} as const;
/** `afd_api_wire::access::provider`: supported Git checkout providers. */
export const REPOSITORY_PROVIDER = {github: "github", gitlab: "gitlab"} as const;
export const TRIGGER_KIND = {webhook: "webhook", appEvent: "app_event", mention: "mention"} as const;

const DecimalSchema = z.string().regex(/^(0|[1-9][0-9]*)$/);
// REST counters are decimal strings. Decode to bigint because nanos can
// exceed Number.MAX_SAFE_INTEGER and must survive rendering without rounding.
const CounterSchema = DecimalSchema.transform((value) => BigInt(value));

/** One row that lets something outside wake a fleet (`GET F/triggers`). */
export const TriggerSchema = z.object({
  id: z.uuidv7(), kind: z.string(), source: z.string(),
  events: z.array(z.string()).nullish(), repositories: z.array(z.string()).nullish(),
  channel: z.string().nullish(), url: z.url().nullish(), created_at: Instant,
});
/** One workspace resource as `GET F/access` projects it for a fleet. */
export const AccessEntrySchema = z.object({
  restriction_id: z.uuidv7().nullable(),
  namespace: z.string().min(1),
  resource_type: z.string().min(1),
  name: z.string().min(1),
  label: z.string().min(1),
  host: z.string().nullable(),
  status: z.enum([ACCESS_STATUS.allowed, ACCESS_STATUS.restricted]),
  pending_gate_id: z.uuidv7().nullable(),
  restricted_at: Instant.nullable(),
});
/** One active per-fleet access restriction (`fleet.access_restrictions`). */
export const AccessRestrictionSchema = z.object({
  id: z.uuidv7(),
  namespace: z.string().min(1),
  name: z.string().min(1),
  created_at: Instant,
});
/** One checkout repository configured on a fleet (`GET F/repositories`). */
export const FleetRepositorySchema = z.object({
  id: z.uuidv7(),
  provider: z.string().min(1),
  repository: z.string().min(1),
  base_branch: z.string().nullable(),
  created_at: Instant,
});

export const FleetSummarySchema = z.object({
  id: z.string(), name: z.string(), status: z.string(),
  created_at: Instant, updated_at: Instant,
  events_processed: CounterSchema, budget_used_nanos: nanosSchema.transform((value) => BigInt(value)),
});
export const FleetListSchema = z.object({
  items: z.array(FleetSummarySchema), total: z.null(), next_cursor: z.string().nullable(),
});
export const FleetDetailSchema = z.object({
  id: z.uuidv7(), name: z.string(), status: z.string(), etag: z.string(),
  model_ref: z.string().min(1), http_egress: z.enum([HTTP_EGRESS.restricted, HTTP_EGRESS.public]), package_domains: z.boolean(),
  schedules: z.array(ScheduleSchema),
  triggers: z.array(TriggerSchema),
  access_restrictions: z.array(AccessRestrictionSchema),
  repositories: z.array(FleetRepositorySchema),
  memory_access: z.object({read: z.boolean(), publish: z.boolean()}),
  created_at: Instant, updated_at: Instant,
  events_processed: DecimalSchema, budget_used_nanos: nanosSchema,
  pending_approvals: z.number().int().nonnegative(),
});

export type NativeFleetSummary = z.infer<typeof FleetSummarySchema>;
export type NativeFleetDetail = z.infer<typeof FleetDetailSchema>;
export type FleetTrigger = z.infer<typeof TriggerSchema>;
export type FleetAccessEntry = z.infer<typeof AccessEntrySchema>;
export type FleetAccessRestriction = z.infer<typeof AccessRestrictionSchema>;
export type FleetRepository = z.infer<typeof FleetRepositorySchema>;
export type HttpEgress = NativeFleetDetail["http_egress"];
