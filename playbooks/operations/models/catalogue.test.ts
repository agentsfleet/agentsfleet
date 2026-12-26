import { describe, expect, test } from "bun:test";
import { z } from "zod";
import { compare, desiredRows, type Model, parseModels, type Price, readModels } from "./catalogue";
import { KEY, model, price, START } from "./test-fixtures";

const NOVEMBER = "2026-11-01T00:00:00.000Z";
const DECEMBER = "2026-12-01T00:00:00.000Z";
const FREE = { input: "0", cached_input: "0", output: "0" };
const RATES = ["input", "cached_input", "output", "cache_write", "cache_write_5m", "cache_write_1h"];
const HOLE = `${KEY}: prices must start with a base price already in force, run with no gap or overlap, and end open and paid`;
const EVERY_PROMPT = `prompts over 0 tokens from ${START}`;
const OUTPUT_UNSOURCED = "max_output_tokens must link to the provider's own site, or to OpenRouter with the reason that site does not settle it";
const LISTED_OUTPUT = { max_output_source_url: "https://openrouter.ai/api/v1/models/z-ai/glm-5.3-flash/endpoints#fireworks",
  max_output_unverified_reason: "Fireworks states no output limit." };

function list(...models: unknown[]): unknown {
  return { pricing_unit: "USD per 1000000 tokens", models };
}

/** Why the list is refused: the message of each broken rule, or the field of each malformed value. */
function refusals(raw: unknown): string[] {
  try {
    parseModels(raw);
    return [];
  } catch (error) {
    if (!(error instanceof z.ZodError)) throw error;
    return error.issues.map((issue) => issue.code === "custom" ? issue.message : issue.path.join("."));
  }
}

test("the real list loads, and every model in it has a price", async () => {
  const changes = compare(desiredRows(await readModels()), []);
  expect(changes.length).toBeGreaterThan(0);
  for (const { mark, prices } of changes) expect([mark, prices.length > 0]).toEqual(["+", true]);
});

describe("dates and amounts leave no token uncharged", () => {
  test.each<[string, Price[]]>([
    ["an end date with no price after it", [price({ effective_until: DECEMBER })]],
    ["a gap between two prices", [price({ effective_until: NOVEMBER }), price({ effective_from: DECEMBER })]],
    ["an overlap", [price({ effective_until: DECEMBER }), price({ effective_from: NOVEMBER })]],
    ["two prices from one date", [price(), price()]],
    ["a price that ends the moment it starts", [price({ effective_until: START }), price()]],
    ["a price that ends before it starts", [price({ effective_from: DECEMBER, effective_until: NOVEMBER }), price({ effective_from: NOVEMBER })]],
    ["no base price", [price({ prompt_tokens_above: 272_000 })]],
    ["a first price that has not started", [price({ effective_from: "9999-01-01T00:00:00.000Z" })]],
    ["a long-prompt price that starts before the base price", [price({ prompt_tokens_above: 272_000 }), price({ effective_from: NOVEMBER })]],
    ["a gap in the long-prompt prices", [price(), price({ prompt_tokens_above: 272_000, effective_until: NOVEMBER }),
      price({ prompt_tokens_above: 272_000, effective_from: DECEMBER })]],
    ["a free window with no price after it", [price({ ...FREE, effective_until: DECEMBER })]],
    ["a free window with a paid price for long prompts alone", [price({ ...FREE, effective_until: DECEMBER }), price({ prompt_tokens_above: 272_000 })]],
    ["a paid price that turns free for good", [price({ effective_until: DECEMBER }), price({ ...FREE, effective_from: DECEMBER })]],
  ])("refuses %s", (_name, prices) => {
    expect(refusals(list(model({ prices })))).toEqual([HOLE]);
  });

  test.each(RATES)("refuses a zero %s with no end, and takes it in a window that a paid price follows", (rate) => {
    const zero = { ...price(), cached_input: "0", [rate]: "0" };
    const paid = price({ effective_from: DECEMBER });
    expect(refusals(list(model({ prices: [zero] })))).toEqual([HOLE]);
    expect(refusals(list(model({ prices: [{ ...zero, effective_until: DECEMBER }, paid] })))).toEqual([]);
  });

  test.each<[string, Price[]]>([
    ["prices written newest first", [price({ effective_from: DECEMBER }), price({ effective_until: DECEMBER })]],
    ["a long-prompt price written before the base price", [price({ prompt_tokens_above: 272_000 }), price()]],
    ["one moment written in two time zones", [price({ effective_until: "2026-12-01T05:30:00+05:30" }), price({ effective_from: DECEMBER })]],
    ["a long-prompt price that starts later than the base price", [price(), price({ prompt_tokens_above: 272_000, effective_from: DECEMBER })]],
  ])("takes %s", (_name, prices) => {
    expect(refusals(list(model({ prices })))).toEqual([]);
  });

  test("refuses cached input dearer than input, and a placeholder price even before a paid one", () => {
    expect(refusals(list(model({ prices: [price({ cached_input: "0.16" })] })))).toEqual([`${KEY}: cached input costs more than input`]);
    const placeholder = price({ input: "0.000000001", cached_input: "0", effective_until: DECEMBER });
    expect(refusals(list(model({ prices: [placeholder, price({ effective_from: DECEMBER })] })))).toEqual([`${KEY}: input is a placeholder, not a price`]);
  });

  test.each(Object.keys(price()))("refuses a price that does not state its %s", (field) => {
    expect(refusals(list({ ...model(), prices: [{ ...price(), [field]: undefined }] }))).toEqual([`models.0.prices.0.${field}`]);
  });

  test.each(["nonsense", "1x", "-1", "", "1e3", ".5", "0,15", "１", "1.0000000001", "NaN", 1, null])("refuses the amount %j", (input) => {
    expect(refusals(list({ ...model(), prices: [{ ...price(), input }] }))).toEqual(["models.0.prices.0.input"]);
  });

  test.each([
    ["0.0375", "37500000"], ["0.1875", "187500000"], ["0.000000001", "1"], ["9223372036.854775807", "9223372036854775807"],
  ])("%s dollars become exactly %s nanodollars", (output, nanos) => {
    expect(desiredRows([model({ prices: [price({ output })] })])[0]?.prices[0]?.output_nanos_per_mtok).toBe(nanos);
  });
});

describe("entries", () => {
  test.each<[string, Partial<Model>]>([
    ["a price must link to the provider's own site", { prices: [price({ source_url: "https://prices.example.com/fireworks.ai" })] }],
    ["a price must link to the provider's own site", { provider: "newcomer", ...LISTED_OUTPUT }],
    ["give the context window, or the reason it is unproved", { context: null }],
    ["give the context window, or the reason it is unproved", { context_unverified_reason: "The API needs a key." }],
    ["context must link to the provider's own API or OpenRouter", { context: { tokens: 1_048_576, source_url: "https://example.com/1M", verified_at: START } }],
    ["max_output_tokens is larger than the context window", { inference: { ...model().inference, max_output_tokens: 1_048_577 } }],
    ["max_input_tokens is larger than the context window", { context: { tokens: 1_050_000, max_input_tokens: 1_050_001, source_url: "https://openrouter.ai/api/v1/models", verified_at: START } }],
    [OUTPUT_UNSOURCED, { max_output_source_url: "https://example.com/limits" }],
    [OUTPUT_UNSOURCED, { max_output_source_url: "https://example.com/limits", max_output_unverified_reason: "No page states it." }],
    [OUTPUT_UNSOURCED, { max_output_source_url: LISTED_OUTPUT.max_output_source_url }],
    ["inputs must include text and repeat nothing", { inference: { ...model().inference, inputs: ["image"] }, inputs_source_url: "https://fireworks.ai/docs" }],
    ["inputs must include text and repeat nothing", { inference: { ...model().inference, inputs: ["text", "text"] }, inputs_source_url: "https://fireworks.ai/docs" }],
    ["inputs need a link to the provider's own site", { inference: { ...model().inference, inputs: ["text"] } }],
    ["inputs need a link to the provider's own site", { inference: { ...model().inference, inputs: ["text"] }, inputs_source_url: "https://example.com/docs" }],
    ["inputs need a link to the provider's own site", { inputs_source_url: "https://fireworks.ai/docs" }],
  ])("%s: %j", (rule, change) => {
    const entry = model(change);
    expect(refusals(list(entry))).toEqual([`${entry.provider}/${entry.model_name}: ${rule}`]);
  });

  test.each(["max_output_source_url", "max_output_verified_at"])("refuses an output limit that does not state its %s", (field) => {
    expect(refusals(list({ ...model(), [field]: undefined }))).toEqual([`models.0.${field}`]);
  });

  test("takes an output limit from OpenRouter when the entry says why", () => {
    expect(refusals(list(model(LISTED_OUTPUT)))).toEqual([]);
  });

  // The daemon refuses a field it does not know, so one here would cost the model its connection.
  test("where a limit was read stays out of the stored row", () => {
    expect(desiredRows(parseModels(list(model(LISTED_OUTPUT))))).toEqual(desiredRows([model()]));
  });

  test("the longest prompt is stored with the connection, and only where a provider has one", () => {
    const context = { tokens: 1_050_000, max_input_tokens: 922_000, source_url: "https://openrouter.ai/api/v1/models", verified_at: START };
    expect(desiredRows(parseModels(list(model({ context }))))[0]?.inference).toEqual({ ...model().inference, max_input_tokens: 922_000 });
    expect(desiredRows([model()])[0]?.inference).toEqual(model().inference);
  });

  test.each([
    ["https://user:pass@api.fireworks.ai/v1", "must hold no sign-in, query or fragment"],
    ["https://api.fireworks.ai/v1?key=1", "must hold no sign-in, query or fragment"],
    ["https://api.fireworks.ai/v1#a", "must hold no sign-in, query or fragment"],
    ["http://api.fireworks.ai/v1", "models.0.inference.base_url"],
  ])("refuses to send a provider's key to %s", (base_url, why) => {
    expect(refusals(list(model({ inference: { ...model().inference, base_url } })))).toEqual([why]);
  });

  test("refuses another unit, an empty list, a model listed twice and a field no entry has", () => {
    expect(refusals({ pricing_unit: "USD per token", models: [model()] })).toEqual(["pricing_unit"]);
    expect(refusals(list())).toEqual(["models"]);
    expect(refusals(list(model(), model()))).toEqual([`${KEY}: listed twice`]);
    expect(refusals(list({ ...model(), enabled: true }))).toEqual(["models.0"]);
  });

  test("a model whose context window is unproved is listed and never stored", () => {
    const unproved = model({ context: null, context_unverified_reason: "The API needs a key." });
    expect(parseModels(list(unproved))).toHaveLength(1);
    expect(desiredRows([unproved])).toEqual([]);
  });
});

describe("the difference an operator reads", () => {
  test("a price that moves shows its old and new dollars, and one that does not is left out", () => {
    const tiers = (long: Partial<Price>) => desiredRows([model({ prices: [price(), price({ prompt_tokens_above: 272_000, ...long })] })]);
    expect(compare(tiers({ input: "0.3", cache_write: "0.1875" }), tiers({ input: "0.25" }))).toEqual([{ mark: "~", model: KEY,
      prices: [`prompts over 272000 tokens from ${START}: input 0.25 → 0.3, cache_write none → 0.1875`] }]);
    expect(compare(tiers({ effective_until: DECEMBER }), tiers({}))).toEqual([{ mark: "~", model: KEY,
      prices: [`prompts over 272000 tokens from ${START}: effective_until none → ${DECEMBER}`] }]);
  });

  test("a new or a dropped model or price shows its dollars against none", () => {
    const now = desiredRows([model()]);
    expect(compare(now, [])).toEqual([{ mark: "+", model: KEY, prices: [`${EVERY_PROMPT}: input none → 0.15, cached_input none → 0.03, output none → 0.5`] }]);
    expect(compare([], now)).toEqual([{ mark: "-", model: KEY, prices: [`${EVERY_PROMPT}: input 0.15 → none, cached_input 0.03 → none, output 0.5 → none`] }]);
    expect(compare(desiredRows([model({ prices: [price({ effective_from: DECEMBER, input: "0.2" })] })]), now)).toEqual([{ mark: "~", model: KEY, prices: [
      `prompts over 0 tokens from ${DECEMBER}: input none → 0.2, cached_input none → 0.03, output none → 0.5`,
      `${EVERY_PROMPT}: input 0.15 → none, cached_input 0.03 → none, output 0.5 → none`,
    ] }]);
  });

  test("a new name or new evidence is a change with no price to read", () => {
    const now = desiredRows([model()]);
    for (const change of [{ display_name: "GLM" }, { prices: [price({ verified_at: DECEMBER })] }])
      expect(compare(desiredRows([model(change)]), now)).toEqual([{ mark: "~", model: KEY, prices: [] }]);
  });

  test("the order of prices and a connection an administrator saved are no difference, and a missing connection is", () => {
    const wanted = desiredRows([model({ prices: [price(), price({ prompt_tokens_above: 272_000 })] })]);
    const live = wanted.map((row) => ({ ...row, prices: row.prices.toReversed(), inference: { api: "chat", base_url: "https://gateway.example.com/v1" } }));
    expect(compare(wanted, live)).toEqual([]);
    expect(compare(wanted, live.map((row) => ({ ...row, inference: null })))).toEqual([{ mark: "~", model: KEY, prices: [] }]);
  });
});
