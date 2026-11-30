import { createHash } from "node:crypto";

export const DECISION_PROVIDER = "typesafe";
// TypeSafe answers `jev-latest` with the version that served it, and only an
// accepted reported version counts: a new one is ignored until it is added here.
export const DECISION_MODEL = "jev-latest";
const DECISION_ACCEPTED = ["jev-1.14.0"];
const DECISION_DOCS = "https://docs.typesafe.ai/api/system-one.md";
// One call per message on Nov 16, 2026: "Save" scored 0.11 and
// "Rename it to billing-digest" 0.81 for "does this ask to change the setup?".
const DECISION_EVIDENCE = '{"requested":"jev-latest","reported":"jev-1.14.0","save":0.11,"rename":0.81}';
const DECISION_VERIFIED_AT = "2026-11-16T10:30:00.000Z";

/** A decision-only catalogue entry: no chat inference, one reviewed TypeSafe profile. */
export function decisionModel() {
  const at = DECISION_VERIFIED_AT;
  return {
    provider: DECISION_PROVIDER, model_id: DECISION_MODEL, prices: [],
    metadata: { display_name: "Task goal check", advanced: true, context_cap_tokens: 8_192,
      context_source_url: DECISION_DOCS, context_verified_at: at },
    decision: {
      enabled: true,
      profile: {
        revision: `acceptance-${DECISION_ACCEPTED.join("+")}`, api: DECISION_PROVIDER, endpoint: "https://api.typesafe.ai/v1/systemone",
        accepted_models: DECISION_ACCEPTED, capabilities: { noul: true, choice: true, score: true }, input_max_bytes: 24_576,
        goal: { questions_revision: "dt-goal-v1", statement_min_bps: 9500,
          continue_action: { probability_bps: 8000, confidence_bps: 7000 }, wait: { probability_bps: 8500, confidence_bps: 7500 } },
        evaluation_digest: createHash("sha256").update(DECISION_EVIDENCE).digest("hex"),
        evaluation_source_url: DECISION_DOCS, evaluated_at: at,
      },
      // TypeSafe publishes no input rate and bills no output tokens; this rate
      // only meters local acceptance.
      prices: [{ effective_from: at, effective_until: null, prompt_tokens_above: 0,
        input_nanos_per_mtok: "1000000000", cached_input_nanos_per_mtok: "1000000000", cache_write_nanos_per_mtok: null,
        cache_write_5m_nanos_per_mtok: null, cache_write_1h_nanos_per_mtok: null, output_nanos_per_mtok: "0",
        source_url: DECISION_DOCS, verified_at: at,
        conditions: "Local acceptance only: TypeSafe publishes no input rate; output tokens are free" }],
    },
  };
}
