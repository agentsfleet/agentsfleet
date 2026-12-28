// The workspace's model catalogue as `GET W/models` serves it, and the label a
// fleet's model reads by.

import { z } from "zod";
import { nanosSchema } from "./nanos";

export const EffortSchema = z.enum(["off", "minimal", "low", "medium", "high", "xhigh", "max"]);
export type Effort = z.infer<typeof EffortSchema>;

export const effortLabel: Record<Effort, string> = {
  off: "Off", minimal: "Minimal", low: "Low", medium: "Medium", high: "High", xhigh: "Extra high", max: "Max",
};

export const ModelsSchema = z.object({items: z.array(z.object({
  ref: z.string(), label: z.string(), provider: z.string(), model: z.string(),
  is_default: z.boolean().optional(),
  context_window_tokens: z.number().int().positive(), max_output_tokens: z.number().int().positive().optional(),
  eligibility: z.object({runtime: z.boolean()}),
  reasoning: z.object({
    levels: z.array(EffortSchema), provider_default: EffortSchema, effective_default: EffortSchema,
  }).optional(),
  pricing: z.object({input_nanos_per_million: nanosSchema, output_nanos_per_million: nanosSchema, runtime_nanos_per_second: nanosSchema}),
})), next_cursor: z.string().nullable()});

export type WorkspaceModel = z.infer<typeof ModelsSchema>["items"][number];

export const MODEL_DEFAULT_UNAVAILABLE = "The model default is unavailable. Choose an effort.";

export function modelDefaultUnavailable(profile: WorkspaceModel["reasoning"]): boolean {
  return profile !== undefined && !profile.levels.includes(profile.effective_default);
}

/** The catalogue's label for a fleet's model, or its ref when the catalogue no longer lists it. */
export function runtimeModelLabel(models: readonly WorkspaceModel[] | null, ref: string): string {
  return models?.find(model => model.ref === ref)?.label ?? ref;
}

/** Read the workspace catalogue in its served order through the caller's transport. */
export async function collectWorkspaceModels(
  readPage: (query: string) => Promise<z.infer<typeof ModelsSchema>>,
): Promise<WorkspaceModel[]> {
  const models: WorkspaceModel[] = [];
  const seen = new Set<string>();
  let cursor: string | null = null;
  do {
    const query: string = cursor === null ? "" : `?${new URLSearchParams({starting_after: cursor})}`;
    const page = await readPage(query);
    models.push(...page.items);
    cursor = page.next_cursor;
    if (cursor !== null && seen.has(cursor)) throw new Error("model pagination repeated a cursor");
    if (cursor !== null) seen.add(cursor);
  } while (cursor !== null);
  return models;
}
