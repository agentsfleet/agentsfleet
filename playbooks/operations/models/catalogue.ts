import Decimal from "decimal.js";
import { z } from "zod";

export type Price = z.infer<typeof priceSchema>;
export type Model = z.infer<typeof modelSchema>;
export type ModelRow = z.infer<typeof modelRowSchema>;
type PriceRow = ModelRow["prices"][number];
/** A model an apply would add, change or delete, with one line for each price that moves. */
export type Change = { mark: "+" | "~" | "-"; model: string; prices: string[] };
type Pair<T> = [key: string, next: T | undefined, old: T | undefined];

const LIST = new URL("../../../rustd/crates/protocol/af_observability/src/semconv/model-library-allowlist.json", import.meta.url);
const NANOS_PER_USD = 1_000_000_000;
// No provider sells input for less, so a smaller amount is a placeholder and not a price.
const LOWEST_INPUT_PRICE = "0.0001";
// A price links to its provider's own site. A new provider needs a line here.
const PROVIDER_SITES: Record<string, string> = {
  anthropic: "platform.claude.com", openai: "developers.openai.com", fireworks: "fireworks.ai",
  openrouter: "openrouter.ai", groq: "console.groq.com", mistral: "docs.mistral.ai", gemini: "ai.google.dev",
  meta: "dev.meta.ai", blazeinfer: "blazeinfer.ai",
};
// OpenRouter publishes the context window and the output limit each provider serves. Most providers show their own only to a key.
const LIMITS_LISTING = "openrouter.ai";
// What a price charges for: a field of the list and, with `_nanos_per_mtok` added, a column.
const RATES = ["input", "cached_input", "output", "cache_write", "cache_write_5m", "cache_write_1h"] as const;

// One spelling for every date, so equal dates are equal strings and an earlier one sorts first.
const instant = z.iso.datetime({ offset: true }).transform((value) => new Date(value).toISOString());
// `abort` ends the check at a malformed value, so the rules below never read one.
const link = z.url({ protocol: /^https$/, abort: true });
// The ninth decimal place is one nanodollar, the unit a column counts, so no price is ever rounded.
const dollars = z.string().regex(/^\d+(\.\d{1,9})?$/, { abort: true });

const priceSchema = z.strictObject({
  effective_from: instant, effective_until: instant.nullable(), prompt_tokens_above: z.int32().nonnegative(),
  input: dollars, cached_input: dollars, output: dollars,
  cache_write: dollars.nullable(), cache_write_5m: dollars.nullable(), cache_write_1h: dollars.nullable(),
  source_url: link, verified_at: instant, conditions: z.string().min(1),
});

const modelSchema = z.strictObject({
  provider: z.string().min(1), model_name: z.string().min(1), display_name: z.string().min(1), advanced: z.boolean(),
  inference: z.strictObject({
    api: z.enum(["chat", "responses", "messages", "gemini", "ollama"]),
    // A provider's key is sent here.
    base_url: link.refine(isPlainAddress, "must hold no sign-in, query or fragment"),
    dialect: z.string().min(1).optional(), max_output_tokens: z.int32().positive(),
    inputs: z.array(z.enum(["text", "image", "pdf", "audio", "video"])).optional(),
  }),
  inputs_source_url: link.optional(),
  // Where `inference.max_output_tokens` was read. The reason says why the provider's own page does not settle it.
  max_output_source_url: link, max_output_verified_at: instant, max_output_unverified_reason: z.string().min(1).optional(),
  // `max_input_tokens` is the longest prompt, when the provider refuses one before the window is full. An apply writes it
  // with the connection, and a run then summarizes at 90 percent of it.
  context: z.strictObject({ tokens: z.int32().positive(), max_input_tokens: z.int32().positive().optional(),
    source_url: link, verified_at: instant }).nullable(),
  context_unverified_reason: z.string().min(1).nullable(),
  prices: z.array(priceSchema),
}).superRefine((model, issues) => {
  const { context, inputs_source_url: inputsLink, inference: { base_url, inputs, max_output_tokens } } = model;
  const onProviderSite = (url: string) => hostOf(url) === PROVIDER_SITES[model.provider];
  const isExplainedListing = hostOf(model.max_output_source_url) === LIMITS_LISTING && model.max_output_unverified_reason !== undefined;
  const rules: Array<[holds: boolean, otherwise: string]> = [
    [leaveNoHole(model.prices), "prices must start with a base price already in force, run with no gap or overlap, and end open and paid"],
    [model.prices.every((price) => new Decimal(price.cached_input).lte(price.input)), "cached input costs more than input"],
    [model.prices.every((price) => isFree(price.input) || new Decimal(price.input).gte(LOWEST_INPUT_PRICE)),
      "input is a placeholder, not a price"],
    [model.prices.every((price) => onProviderSite(price.source_url)), "a price must link to the provider's own site"],
    [(context === null) !== (model.context_unverified_reason === null), "give the context window, or the reason it is unproved"],
    [context === null || [hostOf(base_url), LIMITS_LISTING].includes(hostOf(context.source_url)),
      "context must link to the provider's own API or OpenRouter"],
    [context === null || max_output_tokens <= context.tokens, "max_output_tokens is larger than the context window"],
    [context?.max_input_tokens === undefined || context.max_input_tokens <= context.tokens, "max_input_tokens is larger than the context window"],
    [onProviderSite(model.max_output_source_url) || isExplainedListing,
      "max_output_tokens must link to the provider's own site, or to OpenRouter with the reason that site does not settle it"],
    [inputs === undefined || (inputs.includes("text") && new Set(inputs).size === inputs.length), "inputs must include text and repeat nothing"],
    [inputsLink === undefined ? inputs === undefined : inputs !== undefined && onProviderSite(inputsLink),
      "inputs need a link to the provider's own site"],
  ];
  for (const [holds, otherwise] of rules)
    if (!holds) issues.addIssue({ code: "custom", message: `${identity(model)}: ${otherwise}` });
});

const listSchema = z.object({
  pricing_unit: z.literal("USD per 1000000 tokens"), models: z.array(modelSchema).min(1),
}).superRefine(({ models }, issues) => {
  for (const [name, entries] of Map.groupBy(models, identity))
    if (entries.length > 1) issues.addIssue({ code: "custom", message: `${name}: listed twice` });
});

const nanos = z.string().regex(/^\d+$/);
const modelRowSchema = z.object({
  provider: z.string(), model_name: z.string(), display_name: z.string(), advanced: z.boolean(),
  inference: z.record(z.string(), z.unknown()).nullable(),
  context_cap_tokens: z.int(), context_source_url: z.string(), context_verified_at: instant,
  prices: z.array(z.object({
    effective_from: instant, effective_until: instant.nullable(), prompt_tokens_above: z.int(),
    input_nanos_per_mtok: nanos, cached_input_nanos_per_mtok: nanos, output_nanos_per_mtok: nanos,
    cache_write_nanos_per_mtok: nanos.nullable(), cache_write_5m_nanos_per_mtok: nanos.nullable(),
    cache_write_1h_nanos_per_mtok: nanos.nullable(), source_url: z.string(), verified_at: instant, conditions: z.string(),
  })),
});
/** What `sql/read.sql` answers, one model a row. */
export const liveRowsSchema = z.array(z.object({ model: modelRowSchema }).transform(({ model }) => model));

export async function readModels(): Promise<Model[]> {
  return parseModels(await Bun.file(LIST).json());
}

export function parseModels(list: unknown): Model[] {
  return listSchema.parse(list).models;
}

/** What the database should hold. A model whose context window nobody has proved stays out. */
export function desiredRows(models: Model[]): ModelRow[] {
  return models.flatMap(({ context, prices, inference, ...model }) => context === null ? [] : [modelRowSchema.parse({
    ...model, inference: { ...inference, ...(context.max_input_tokens && { max_input_tokens: context.max_input_tokens }) },
    context_cap_tokens: context.tokens, context_source_url: context.source_url, context_verified_at: context.verified_at,
    prices: prices.map((price) => ({ ...price,
      ...Object.fromEntries(RATES.map((rate) => [`${rate}_nanos_per_mtok`, toNanos(price[rate])])) })),
  })]);
}

/** What an apply would change, with the old and the new dollars of every price that moves. */
export function compare(wanted: ModelRow[], live: ModelRow[]): Change[] {
  return pair(wanted, live, identity).flatMap(([model, next, old]): Change[] => {
    const prices = pair(next?.prices ?? [], old?.prices ?? [], tierOf).filter(([, to, from]) => !Bun.deepEquals(to, from));
    const mark = old === undefined ? "+" : next === undefined ? "-" : "~";
    // A saved connection is never overwritten, so it is no difference.
    const same = next && old
      && Bun.deepEquals({ ...next, inference: old.inference ?? next.inference, prices: [] }, { ...old, prices: [] });
    return same && prices.length === 0 ? [] : [{ mark, model, prices: prices.flatMap(priceLine) }];
  });
}

export function identity({ provider, model_name }: { provider: string; model_name: string }): string {
  return `${provider}/${model_name}`;
}

/** One moved price in the list's own words, or nothing when only its evidence changed. */
function priceLine([tier, next, old]: Pair<PriceRow>): string[] {
  const before = new Map(inDollars(old));
  const moved = inDollars(next).filter(([field, value]) => value !== before.get(field));
  return moved.length === 0 ? [] : [`${tier}: ${moved.map(([field, value]) => `${field} ${before.get(field)} → ${value}`).join(", ")}`];
}

function inDollars(price: PriceRow | undefined): Array<[field: string, value: string]> {
  const rates = RATES.map((rate): [string, string] => {
    const amount = price?.[`${rate}_nanos_per_mtok`] ?? null;
    return [rate, amount === null ? "none" : new Decimal(amount).div(NANOS_PER_USD).toFixed()];
  });
  return [...rates, ["effective_until", price?.effective_until ?? "none"]];
}

/** Matches the entries of two lists by key. A side with no such entry holds nothing. */
function pair<T>(next: T[], old: T[], keyOf: (entry: T) => string): Array<Pair<T>> {
  const after = new Map(next.map((entry) => [keyOf(entry), entry]));
  const before = new Map(old.map((entry) => [keyOf(entry), entry]));
  return [...new Set([...after.keys(), ...before.keys()])].map((key) => [key, after.get(key), before.get(key)]);
}

/**
 * The daemon charges nothing for tokens no price covers, so a model's prices leave no hole. The first one covers every
 * prompt and is already in force, because an apply deletes every price the list lacks. Each prompt size then runs from
 * date to date with no gap or overlap, up to a price that is open and paid. A free window is legal, because a paid
 * price has to follow it.
 */
function leaveNoHole(prices: Price[]): boolean {
  const byDate = prices.toSorted((left, right) => Date.parse(left.effective_from) - Date.parse(right.effective_from)
    || left.prompt_tokens_above - right.prompt_tokens_above);
  const sizes = [...Map.groupBy(byDate, (price) => price.prompt_tokens_above).values()];
  const [first] = byDate;
  if (first === undefined || first.effective_from > new Date().toISOString()) return false;
  return first.prompt_tokens_above === 0 && sizes.every((size) => size.every((price, index) => {
    const next = size[index + 1];
    if (next === undefined) return price.effective_until === null && !RATES.some((rate) => isFree(price[rate]));
    return price.effective_from < next.effective_from && price.effective_until === next.effective_from;
  }));
}

function isFree(amount: string | null): boolean {
  return amount !== null && new Decimal(amount).isZero();
}

function toNanos(amount: string | null): string | null {
  return amount === null ? null : new Decimal(amount).mul(NANOS_PER_USD).toFixed(0);
}

function hostOf(url: string): string {
  return new URL(url).hostname;
}

function isPlainAddress(url: string): boolean {
  const { href, origin, pathname } = new URL(url);
  return href === origin + pathname;
}

function tierOf(price: PriceRow): string {
  return `prompts over ${price.prompt_tokens_above} tokens from ${price.effective_from}`;
}
