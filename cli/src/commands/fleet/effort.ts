import { Schema } from "effect";

export const EFFORT_LEVELS = ["off", "minimal", "low", "medium", "high", "xhigh", "max"] as const;
export const EFFORT_CHOICES = [...EFFORT_LEVELS, "default"] as const;
export const EffortSchema = Schema.Literals(EFFORT_LEVELS);
export type EffortChoice = (typeof EFFORT_CHOICES)[number];
