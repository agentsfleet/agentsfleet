/**
 * dispatcher-ops.ts — webhook signing, durable-task schemas, and goal-check readers
 * shared across Dispatcher's release-operations acceptance journey.
 */
import type { TurnDetail } from "@/lib/api/turns";
import * as crypto from "node:crypto";
import { z } from "zod";
import { TriggerSchema } from "@/lib/api/fleet-detail";
import { DURABLE_TASK_STATUS } from "@/lib/api/tasks";
import { readDurableTaskActivityHistory } from "@/lib/task-activity";

const RENDER_TIMEOUT_MS = 15_000;

export const VERIFIER = { scheme: "body-hex-sha256", header: "x-owl-signature" } as const;
export const SIGNATURE_INVALID = "UZ-WH-010";
export const FINISHED_TASK_STATES: readonly string[] = [
  DURABLE_TASK_STATUS.done,
  DURABLE_TASK_STATUS.blocked,
  DURABLE_TASK_STATUS.cancelled,
];

export const TriggersSchema = z.object({ items: z.array(TriggerSchema) });
export const AcceptedSchema = z.object({ turn_id: z.string().min(1), replayed: z.boolean() });
export const RefusedSchema = z.object({ error_code: z.string() });
export const SteerBodySchema = z.object({
  sender_fleet_id: z.string(),
  sender_fleet_name: z.string(),
  sender_turn_id: z.string(),
});
export const TasksSchema = z.object({
  items: z.array(z.object({ id: z.uuidv7(), title: z.string().min(1), status: z.string() })),
});
export const TaskSchema = z.object({
  context: z.object({
    objective: z.string(),
    state: z.string(),
    questions: z.array(z.object({
      name: z.string(),
      question: z.object({
        instructions: z.string(),
        criteria: z.object({ true: z.string().min(1), false: z.string().min(1) }),
      }),
    })).min(1),
    usage: z.object({ runs: z.number().int(), decision_calls: z.number().int() }),
  }),
});
export const StartedSchema = z.object({
  source_turn_id: z.uuidv7().nullish(),
  objective: z.string().min(1),
  statements: z.array(z.object({
    id: z.string().min(1),
    question: z.string().min(1),
    yes: z.string().min(1),
    no: z.string().min(1),
  })).length(1),
});
export const CallRecordSchema = z.object({
  arguments: z.record(z.string(), z.unknown()),
  truncated_arguments: z.literal(false),
});
export const CreatedScheduleSchema = z.object({ schedule_id: z.string().min(1) });

export function signWebhook(secret: string, body: string): string {
  return `sha256=${crypto.createHmac("sha256", secret).update(body).digest("hex")}`;
}

export async function postWebhook(
  url: string,
  body: string,
  signed: string,
): Promise<{ status: number; answer: unknown }> {
  const response = await fetch(url, {
    method: "POST",
    body,
    signal: AbortSignal.timeout(RENDER_TIMEOUT_MS),
    headers: { "content-type": "application/json", [VERIFIER.header]: signed },
  });
  return { status: response.status, answer: await response.json() };
}

export function goalChecks(turn: TurnDetail): string[] {
  return (readDurableTaskActivityHistory(turn.durable_task_activity)?.items ?? [])
    .filter((item) => item.progress.operation === "goal")
    .map((item) => item.kind);
}
