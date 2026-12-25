import {Schema} from "effect";

const text = Schema.String.check(Schema.isMinLength(1), Schema.isPattern(/^[^\0]*$/u));
const bps = Schema.Number.check(Schema.isInt(), Schema.isBetween({minimum: 0, maximum: 10000}));
const threshold = Schema.Struct({probability_bps: bps, confidence_bps: bps});
const goal = Schema.Struct({
  questions_revision: Schema.Literal("dt-goal-v1"), statement_min_bps: bps,
  continue_action: threshold, wait: threshold,
});
export const DecisionProfileSchema = Schema.Struct({
  revision: text.check(Schema.isPattern(/^[A-Za-z0-9_.:-]+$/u)),
  api: Schema.Literals(["typesafe", "openai", "perplexity", "cloudflare"]),
  endpoint: text,
  capabilities: Schema.Struct({noul: Schema.Boolean, choice: Schema.Boolean, score: Schema.Boolean}),
  input_max_bytes: Schema.Number.check(Schema.isInt(), Schema.isGreaterThanOrEqualTo(1)),
  goal,
});
