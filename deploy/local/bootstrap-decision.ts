export const DECISION_PROVIDER = "typesafe";
export const DECISION_MODEL = "jev-latest";
const DECISION_DOCS = "https://docs.typesafe.ai/api/system-one.md";
const DECISION_VERIFIED_AT = "2026-11-16T10:30:00.000Z";
// TypeSafe reads 262k tokens per request and per question with the long-context
// header (https://docs.typesafe.ai/models.md#long-context, verified Jan 1, 2027).
// Structured JSON and log evidence tokenizes around two bytes per token, so the
// local byte guard budgets half of four bytes per token (Indy, Jan 1, 2027).
const DECISION_LIMITS = "https://docs.typesafe.ai/models.md#long-context";
const DECISION_LIMITS_VERIFIED_AT = "2027-01-01T05:30:00.000Z";
const DECISION_CONTEXT_TOKENS = 262_000;
const BYTES_PER_TOKEN = 2;

/** A decision-only catalogue entry: no chat inference, one TypeSafe profile. */
export function decisionModel() {
  return {
    provider: DECISION_PROVIDER, model_id: DECISION_MODEL, prices: [],
    metadata: { display_name: "Task goal check", advanced: true, context_cap_tokens: DECISION_CONTEXT_TOKENS,
      context_source_url: DECISION_LIMITS, context_verified_at: DECISION_LIMITS_VERIFIED_AT },
    decision: {
      enabled: true,
      profile: {
        revision: "acceptance-262k-8000", api: DECISION_PROVIDER, endpoint: "https://api.typesafe.ai/v1/systemone",
        capabilities: { noul: true, choice: true, score: true }, input_max_bytes: DECISION_CONTEXT_TOKENS * BYTES_PER_TOKEN,
        goal: { questions_revision: "dt-goal-v1", statement_min_bps: 8000,
          continue_action: { probability_bps: 8000, confidence_bps: 7000 }, wait: { probability_bps: 8500, confidence_bps: 7500 } },
      },
      // TypeSafe publishes no input rate and bills no output tokens; this rate
      // only meters local acceptance.
      prices: [{ effective_from: DECISION_VERIFIED_AT, effective_until: null, prompt_tokens_above: 0,
        input_nanos_per_mtok: "1000000000", cached_input_nanos_per_mtok: "1000000000", cache_write_nanos_per_mtok: null,
        cache_write_5m_nanos_per_mtok: null, cache_write_1h_nanos_per_mtok: null, output_nanos_per_mtok: "0",
        source_url: DECISION_DOCS, verified_at: DECISION_VERIFIED_AT,
        conditions: "Local acceptance only: TypeSafe publishes no input rate; output tokens are free" }],
    },
  };
}
