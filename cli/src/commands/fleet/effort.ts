import { Schema } from "effect";
import { ui } from "../../output/index.ts";

export type EffortChoice = (typeof EFFORT_CHOICES)[number];
export const EFFORT_LEVELS = ["off", "minimal", "low", "medium", "high", "xhigh", "max"] as const;
export const EFFORT_CHOICES = [...EFFORT_LEVELS, "default"] as const;
export const EffortSchema = Schema.Literals(EFFORT_LEVELS);
const EFFORT_LABEL = {
  off: "Off", minimal: "Minimal", low: "Low", medium: "Medium", high: "High", xhigh: "Extra high", max: "Max",
} as const;
const isFallback = Schema.is(Schema.Struct({
  requested: EffortSchema,
  default_level: Schema.optional(EffortSchema),
}));

export const requestedEffort = (level: typeof EffortSchema.Type | undefined): string =>
  `Requested effort · ${level ? EFFORT_LABEL[level] : "Model default"}`;

/** A malformed advisory must never hide the answer or print untrusted text. */
export const effortNotice = (raw: unknown): string | undefined => {
  if (raw === undefined || !isFallback(raw)) return undefined;
  const level = raw.default_level ? ` (${EFFORT_LABEL[raw.default_level]})` : "";
  return ui.dim(`${EFFORT_LABEL[raw.requested]} is unavailable. Used model default${level}.`);
};
