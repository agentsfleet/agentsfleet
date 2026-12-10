// Schedule rows and their vocabulary, free of transport so navigation and
// client components read them without loading a request module.

import { z } from "zod";
import { Instant } from "./decode";

export const SCHEDULE_RUN_STATE = {
  scheduled: "scheduled", paused: "paused", unavailable: "next_run_unavailable",
} as const;

// The daemon's native PostgreSQL schedule `View`.
export const ScheduleSchema = z.object({
  schedule_id: z.string(), fleet_id: z.string(),
  cron: z.string(), timezone: z.string(), message: z.string(), status: z.string(),
  description: z.string().min(1), run_state: z.string(), next_run_at: Instant.nullable(),
});

export type Schedule = z.infer<typeof ScheduleSchema>;
