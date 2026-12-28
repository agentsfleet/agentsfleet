import { z } from "zod";
import { Instant } from "./decode";
import { nanosSchema } from "./nanos";
import { EffortSchema } from "./workspace-models";

// Optional telemetry stays unknown; it must never become an invented zero.
const Count = z.number().int().nullable().default(null);
const Text = z.string().nullable().default(null);
export const EffortFallbackSchema = z.object({requested: EffortSchema, default_level: EffortSchema.optional()});
export const TurnRowSchema = z.object({
  turn_id: z.string(), fleet_id: z.string(), workspace_id: z.string(), actor: z.string(),
  event_type: z.string(), status: z.string(),
  tokens: Count, wall_ms: Count, cost_nanos: nanosSchema.nullable().default(null),
  effort_fallback: EffortFallbackSchema.optional().catch(undefined),
  failure_label: Text, failure_detail: Text, resumes_turn_id: Text,
  durable_task_id: z.string().nullish(), durable_task_title: z.string().nullish(),
  created_at: Instant, updated_at: Instant,
});

export const TurnsPageSchema = z.object({items: z.array(TurnRowSchema), next_cursor: z.string().nullable()});
// The message endpoint also includes text and tool receipts.
export const HistoryPage = TurnsPageSchema.extend({items: z.array(TurnRowSchema.loose())});
export type TurnRow = z.infer<typeof TurnRowSchema>;
export type TurnsPage = z.infer<typeof TurnsPageSchema>;
