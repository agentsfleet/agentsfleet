import { SQL } from "bun";
import type { Model, Price } from "./catalogue";

/** The integration lane names a migrated database here. The database cases skip without one. */
export const DATABASE_URL = Bun.env.TEST_CATALOGUE_DATABASE_URL;
export const MODEL_NAME = "accounts/fireworks/models/glm-5p3-flash";
export const KEY = `fireworks/${MODEL_NAME}`;
export const START = "2026-10-18T12:00:00.000Z";

export function price(overrides: Partial<Price> = {}): Price {
  return { effective_from: START, effective_until: null, prompt_tokens_above: 0,
    input: "0.15", cached_input: "0.03", output: "0.5", cache_write: null, cache_write_5m: null, cache_write_1h: null,
    source_url: "https://fireworks.ai/models/fireworks/glm-5p3-flash", verified_at: START,
    conditions: "Standard synchronous inference.", ...overrides };
}

export function model(overrides: Partial<Model> = {}): Model {
  return { provider: "fireworks", model_name: MODEL_NAME, display_name: "GLM 5.3 Flash", advanced: false,
    inference: { api: "chat", base_url: "https://api.fireworks.ai/inference/v1", max_output_tokens: 943_718 },
    max_output_source_url: "https://fireworks.ai/models/fireworks/glm-5p3-flash", max_output_verified_at: START,
    context: { tokens: 1_048_576, source_url: `https://api.fireworks.ai/v1/${MODEL_NAME}`, verified_at: START },
    context_unverified_reason: null, prices: [price()], ...overrides };
}

export function openDatabase(): SQL {
  return new SQL(DATABASE_URL ?? "postgres://unset", { max: 1 });
}

export async function deleteModels(database: SQL): Promise<void> {
  await database`DELETE FROM model.platform_models`;
}
