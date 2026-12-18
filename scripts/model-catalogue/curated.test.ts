import { describe, expect, test } from "bun:test";
import { z } from "zod";
import { catalogueModelNames, isCuratedModel, isOfficialPriceSource } from "./curated";
import { CATALOGUE_URL, catalogueReport, parseCatalogue, readCatalogue } from "./catalogue";
import { catalogueFixture, modelFixture, priceFixture } from "./test-fixtures";

describe("curated catalogue bounds", () => {
  test("Fireworks MiniMax uses its native route and standard serverless prices", async () => {
    const catalogue = await readCatalogue(CATALOGUE_URL);
    // pin test: literal is the contract
    expect(catalogue.models.find(model => model.provider === "fireworks" && model.model_name === "accounts/fireworks/models/minimax-m3p1-flash"))
      // pin test: literal is the contract
      .toMatchObject({context: {tokens: 1048576}, inference: {api: "chat", base_url: "https://api.fireworks.ai/inference/v1"},
        // pin test: literal is the contract
        prices: [{input: "0.15", cached_input: "0.015", output: "0.60"}]});
  });

  test("Muse Ember 1.1 stays on Meta's own API, free until its dated window ends, for a workspace's own key", async () => {
    const catalogue = await readCatalogue(CATALOGUE_URL);
    // pin test: literal is the contract
    expect(catalogue.models.find(model => model.provider === "meta" && model.model_name === "muse-ember-1.1"))
      // pin test: literal is the contract
      .toMatchObject({context: {tokens: 1048576}, inference: {api: "chat", base_url: "https://api.meta.ai/v1", max_output_tokens: 524288},
        // pin test: literal is the contract
        prices: [{input: "0", cached_input: "0", output: "0", effective_until: "2026-12-16T08:00:00Z"},
          {effective_from: "2026-12-16T08:00:00Z", input: "0.07", cached_input: "0.002", output: "0.35", effective_until: null}]});
  });

  test("Muse Ember runs through OpenRouter at its paid rate", async () => {
    const catalogue = await readCatalogue(CATALOGUE_URL);
    // pin test: literal is the contract
    expect(catalogue.models.find(model => model.provider === "openrouter" && model.model_name === "meta/muse-ember"))
      // pin test: literal is the contract
      .toMatchObject({context: {tokens: 1048576}, inference: {api: "chat", base_url: "https://openrouter.ai/api/v1", max_output_tokens: 943718},
        // pin test: literal is the contract
        prices: [{input: "0.10", cached_input: "0.004", cache_write: "0.125", output: "0.50", effective_until: null}]});
  });

  test("BlazeInfer Qwen4 35B A3B seeds with the context its models list reports", async () => {
    const catalogue = await readCatalogue(CATALOGUE_URL);
    // pin test: literal is the contract
    expect(catalogue.models.find(model => model.provider === "blazeinfer" && model.model_name === "qwen/qwen4-35b-a3b"))
      // pin test: literal is the contract
      .toMatchObject({context: {tokens: 1048576, source_url: "https://blaze.e2enetworks.net/v1/models#qwen/qwen4-35b-a3b"},
        // pin test: literal is the contract
        inference: {api: "chat", base_url: "https://blaze.e2enetworks.net/v1", max_output_tokens: 262144},
        // pin test: literal is the contract
        prices: [{input: "0.06", cached_input: "0.006", output: "0.48"}]});
    expect(catalogueReport(catalogue)).not.toContainEqual(expect.stringContaining("NOT SEEDED"));
  });

  test("BlazeInfer DeepSeek V4.1 Flash reads text and image with no dialect", async () => {
    const catalogue = await readCatalogue(CATALOGUE_URL);
    const deepseek = catalogue.models.find(
      (model) => model.provider === "blazeinfer" && model.model_name === "deepseek-ai/deepseek-v4.1-flash-1214",
    );
    expect(deepseek).toMatchObject({
      context: { tokens: 1048576, source_url: "https://blaze.e2enetworks.net/v1/models#deepseek-ai/deepseek-v4.1-flash-1214" },
      inference: { api: "chat", base_url: "https://blaze.e2enetworks.net/v1", max_output_tokens: 943718 },
      prices: [{ input: "0.045", cached_input: "0.006", output: "0.50" }],
    });
    expect(deepseek?.inference.dialect).toBeUndefined();
    expect(deepseek?.inference.inputs).toBeUndefined();
    expect(deepseek?.inputs_source_url).toBeUndefined();
  });

  test("stated inputs cover Messages, Responses, Gemini, and text-only Groq entries", async () => {
    const catalogue = await readCatalogue(CATALOGUE_URL);
    for (const model of catalogue.models.filter((entry) => entry.inference.api === "messages" || entry.inference.api === "responses")) {
      expect(model.inference.inputs).toEqual(["text", "image", "pdf"]);
      expect(model.inputs_source_url).toBeDefined();
    }
    for (const model of catalogue.models.filter((entry) => entry.inference.api === "gemini")) {
      expect(model.inference.inputs).toEqual(["text", "image", "pdf", "audio", "video"]);
      expect(model.inputs_source_url).toBeDefined();
    }
    const groq = catalogue.models.find((entry) => entry.provider === "groq" && entry.model_name === "openai/gpt-oss-120b");
    expect(groq?.inference.inputs).toEqual(["text"]);
    expect(groq?.inputs_source_url).toBe("https://console.groq.com/docs/model/openai/gpt-oss-120b");
  });

  test.each(["input", "cached_input", "output", "cache_write", "cache_write_5m", "cache_write_1h"])(
    "models refuse an open-ended decimal zero in %s", (field) => {
      const subject = modelFixture({ prices: [priceFixture({ [field]: "0.0" })] });
      expect(() => parseCatalogue(catalogueFixture([subject]))).toThrow("a zero price needs an effective_until");
    });

  test.each(["input", "cached_input", "output", "cache_write", "cache_write_5m", "cache_write_1h"])(
    "a dated free window admits zero in %s before the paid rate", (field) => {
      const free = priceFixture({ [field]: "0", ...(field === "input" ? { cached_input: "0" } : {}),
        effective_until: "2026-12-16T08:00:00Z" });
      const paid = priceFixture({ effective_from: "2026-12-16T08:00:00Z" });
      expect(() => parseCatalogue(catalogueFixture([modelFixture({ prices: [free, paid] })]))).not.toThrow();
    });

  test.each([
    ["a paid input with a zero output and no successor",
      [priceFixture({ output: "0", effective_until: "2026-12-16T08:00:00Z" })]],
    ["a closed paid row, then a free window with no successor",
      [priceFixture({ effective_until: "2026-12-01T00:00:00Z" }),
        priceFixture({ input: "0", cached_input: "0", output: "0", effective_from: "2026-12-01T00:00:00Z", effective_until: "2099-01-01T00:00:00Z" })]],
    ["a free base tier paired only with a paid higher tier",
      [priceFixture({ input: "0", cached_input: "0", output: "0", effective_until: "2026-12-16T08:00:00Z" }),
        priceFixture({ prompt_tokens_above: 200000 })]],
    ["a free base tier whose paid rate starts after a gap",
      [priceFixture({ input: "0", cached_input: "0", output: "0", effective_until: "2026-12-16T08:00:00Z" }),
        priceFixture({ effective_from: "2026-12-17T00:00:00Z" })]],
    ["a free window handing over to a paid rate that ends",
      [priceFixture({ input: "0", cached_input: "0", output: "0", effective_until: "2026-12-16T08:00:00Z" }),
        priceFixture({ effective_from: "2026-12-16T08:00:00Z", effective_until: "2027-01-01T00:00:00Z" })]],
  ])("refuses %s", (_shape, prices) => {
    expect(() => parseCatalogue(catalogueFixture([modelFixture({ prices })])))
      .toThrow("a free window needs a paid rate from its effective_until onward in the same tier");
  });

  test("a free window alone stays out: the paid rate after it is required", () => {
    const free = priceFixture({ input: "0", cached_input: "0", output: "0", effective_until: "2026-12-16T08:00:00Z" });
    expect(() => parseCatalogue(catalogueFixture([modelFixture({ prices: [free] })])))
      .toThrow("sentinel-sized input prices cannot enter the curated catalogue");
  });

  test("the allowlist includes native and routed Gemini independently", () => {
    expect(isCuratedModel(modelFixture({ provider: "gemini", model_name: "gemini-4-argon" }))).toBe(true);
    expect(isCuratedModel(modelFixture({ provider: "openrouter", model_name: "google/gemini-4-argon" }))).toBe(true);
    expect(isCuratedModel(modelFixture({ model_name: "accounts/fireworks/models/deepseek-v4-pro-0813" }))).toBe(false);
    expect(() => parseCatalogue(catalogueFixture([modelFixture({ model_name: "unrequested-model" })]))).toThrow("not a curated identity");
  });

  test("every Gemini 4 row states Google's 65,536-token output limit, not its context window", async () => {
    const catalogue = await readCatalogue(CATALOGUE_URL);
    const gemini = catalogue.models.filter(model => model.model_name.includes("gemini-4"));
    expect(gemini.length).toBeGreaterThan(0);
    // pin test: literal is the contract
    for (const model of gemini) expect(model.inference.max_output_tokens).toBe(65_536);
  });

  test("membership and safe diagnostic names come from the allowlist", async () => {
    const catalogue = await readCatalogue(CATALOGUE_URL);
    expect(catalogue.models).toHaveLength(25);
    expect(catalogue.models.every(isCuratedModel)).toBe(true);
    expect([...catalogueModelNames]).toEqual([...new Set(catalogue.models.map((model) => model.model_name))]);
    expect(() => parseCatalogue(catalogueFixture([modelFixture(), modelFixture()])))
      .toThrow("duplicate model identity");
  });

  test("a quoted price belongs to the provider's official host", () => {
    expect(isOfficialPriceSource("fireworks", priceFixture().source_url)).toBe(true);
    expect(() => parseCatalogue(catalogueFixture([modelFixture({ prices: [priceFixture({ source_url: "https://api.moonshot.cn/pricing" })] })])))
      .toThrow("provider's official page");
    expect(() => parseCatalogue(catalogueFixture([modelFixture({ prices: [priceFixture({ cached_input: "0.16" })] })])))
      .toThrow("cached_input exceeds input");
    expect(() => parseCatalogue(catalogueFixture([modelFixture({ prices: [priceFixture({ input: "0.000000001", cached_input: "0.000000001" })] })])))
      .toThrow("sentinel-sized input prices");
  });

  test.each(["nonsense", "1x", "NaN", "-1", "", 0, null, {}])("malformed money stays a schema error: %j", (input) => {
    const raw = catalogueFixture();
    const model = modelFixture();
    const price = { ...priceFixture(), input };
    expect(() => parseCatalogue({ ...raw, models: [{ ...model, prices: [price] }] })).toThrow(z.ZodError);
  });
});
