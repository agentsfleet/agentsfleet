import { afterAll, beforeEach, describe, expect, test } from "bun:test";
import { desiredRows, type Model, readModels } from "./catalogue";
import { report, seedModels } from "./seed";
import { DATABASE_URL, deleteModels, KEY, model, MODEL_NAME, openDatabase, price, START } from "./test-fixtures";

const database = openDatabase();
const NOTHING = { changes: [], applied: false };
const DECEMBER = "2026-12-01T00:00:00.000Z";
const COMMAND_TIMEOUT_MS = 20_000;
const CONNECTIONS = 8;
const CALLERS = 100;

const apply = (...models: Model[]) => seedModels(database, desiredRows(models), true);

/** Every stored byte an apply could touch: rows, identifiers, clocks and the revision. */
async function stored(): Promise<unknown> {
  const [row] = await database`SELECT (SELECT jsonb_agg(m ORDER BY m.id) FROM model.platform_models AS m) AS models,
    (SELECT jsonb_agg(p ORDER BY p.id) FROM model.platform_model_prices AS p) AS prices,
    (SELECT to_jsonb(r) FROM model.revision AS r) AS revision`;
  return row;
}

async function revision(): Promise<bigint> {
  const [row] = await database`SELECT number::text FROM model.revision WHERE id = 1`;
  return BigInt(row.number);
}

/** The chat prices, oldest first, with the row each one is stored in. */
async function chatPrices(): Promise<Array<{ id: string; tokens: number; input: string; ends: unknown }>> {
  return [...await database`SELECT id::text, prompt_tokens_above AS tokens, input_nanos_per_mtok::text AS input, effective_until AS ends
    FROM model.platform_model_prices WHERE decision_revision_id IS NULL ORDER BY effective_from, prompt_tokens_above`];
}

test("the report names a model left out, then each change with its prices, then the counts", () => {
  const unproved = model({ context: null, context_unverified_reason: "The API needs a key." });
  expect(report([model(), unproved], { applied: true, changes: [
    { mark: "+", model: "fireworks/new", prices: ["prompts over 0 tokens from today: input none → 1"] }, { mark: "~", model: KEY, prices: [] },
  ] })).toEqual([`NOT SEEDED ${KEY}: The API needs a key.`, "Each price is old → new, in dollars per million tokens.",
    "  + fireworks/new", "      prompts over 0 tokens from today: input none → 1", `  ~ ${KEY}: prices unchanged`,
    "1 added; 1 changed; 0 deleted", "✓ published"]);
});

describe.skipIf(!DATABASE_URL)("publishing the models", () => {
  beforeEach(() => deleteModels(database));
  afterAll(() => database.close());

  test("a diff of the real list writes nothing, an apply writes it all once, and a second apply writes nothing", async () => {
    const wanted = desiredRows(await readModels());
    const empty = await stored();
    const before = await revision();
    const { changes, applied } = await seedModels(database, wanted);
    expect([changes.length, applied]).toEqual([wanted.length, false]);
    expect(await stored()).toEqual(empty);
    expect(await seedModels(database, wanted, true)).toEqual({ changes, applied: true });
    expect(await revision()).toBe(before + 1n);
    const full = await stored();
    expect(await seedModels(database, wanted, true)).toEqual(NOTHING);
    expect(await stored()).toEqual(full);
  });

  test("the command prints the old and the new dollars of a price before it writes them", async () => {
    const command = (...flags: string[]) => Bun.spawnSync([process.execPath, `${import.meta.dir}/seed.ts`, ...flags],
      { env: { ...process.env, DATABASE_URL }, timeout: COMMAND_TIMEOUT_MS }).stdout.toString();
    command("--apply");
    await database`UPDATE model.platform_model_prices SET input_nanos_per_mtok = 123 WHERE id = (SELECT id FROM model.platform_model_prices LIMIT 1)`;
    expect(command()).toMatch(/^Each price is .*\n {2}~ .*\n {6}prompts over \d+ tokens from \S+: input 0\.000000123 → [\d.]+\n0 added; 1 changed; 0 deleted\n✓ nothing written\n$/);
    expect(command("--apply")).toEndWith("0 added; 1 changed; 0 deleted\n✓ published\n");
    expect(command("--apply")).toBe("0 added; 0 changed; 0 deleted\n✓ nothing written\n");
  });

  test("an apply writes every column that changed and its date, so the next diff is empty", async () => {
    const [before, after] = [model(), model({ display_name: "Renamed", advanced: true,
      context: { tokens: 2_000_000, source_url: "https://openrouter.ai/api/v1/models", verified_at: DECEMBER },
      prices: [price({ input: "2", cached_input: "1", output: "3", cache_write: "4", cache_write_5m: "5", cache_write_1h: "6",
        source_url: "https://fireworks.ai/pricing", verified_at: DECEMBER, conditions: "Batch inference." })] })];
    for (const entry of [before, after, before]) {
      await database`UPDATE model.platform_models SET updated_at = 'epoch'`;
      await database`UPDATE model.platform_model_prices SET updated_at = 'epoch'`;
      expect((await apply(entry)).applied).toBeTrue();
      expect(await seedModels(database, desiredRows([entry]))).toEqual(NOTHING);
      expect([...await database`SELECT m.updated_at > 'epoch' AS model, p.updated_at > 'epoch' AS price FROM model.platform_models AS m
        JOIN model.platform_model_prices AS p ON p.platform_model_id = m.id`]).toEqual([{ model: true, price: true }]);
    }
  });

  test("every amount is stored to the nanodollar, one too large is refused, and one the provider does not charge stays empty", async () => {
    await apply(model({ prices: [price({ input: "0.0375", cached_input: "0.006", output: "9223372036.854775807", cache_write: "0.000000001", cache_write_1h: "0.1875" })] }));
    expect([...await database`SELECT input_nanos_per_mtok::text AS input, cached_input_nanos_per_mtok::text AS cached, output_nanos_per_mtok::text AS output,
      cache_write_nanos_per_mtok::text AS write, cache_write_5m_nanos_per_mtok AS write_5m, cache_write_1h_nanos_per_mtok::text AS write_1h
      FROM model.platform_model_prices`]).toEqual([{ input: "37500000", cached: "6000000", output: "9223372036854775807",
      write: "1", write_5m: null, write_1h: "187500000" }]);
    await expect(apply(model({ prices: [price({ output: "9223372036.854775808" })] }))).rejects.toMatchObject({ errno: "22003" });
  });

  test("a new rate keeps the price's row, an ended price stays beside the next one, and what the list drops is deleted", async () => {
    await apply(model({ prices: [price(), price({ prompt_tokens_above: 272_000 })] }), model({ model_name: "dropped" }));
    const [original] = await chatPrices();
    await apply(model({ prices: [price({ input: "0.2", effective_until: DECEMBER }), price({ effective_from: DECEMBER, input: "0.4" })] }));
    expect(await chatPrices()).toEqual([{ ...original, input: "200000000", ends: new Date(DECEMBER) },
      { id: expect.any(String), tokens: 0, input: "400000000", ends: null }]);
    expect([...await database`SELECT provider || '/' || model_name AS name FROM model.platform_models`]).toEqual([{ name: KEY }]);
  });

  test("a connection an administrator saved survives a price change, and a missing one is filled", async () => {
    const gateway = { api: "chat", base_url: "https://gateway.example.com/v1", max_output_tokens: 9 };
    const connection = async () => (await database`SELECT inference FROM model.platform_models`)[0].inference;
    await apply(model());
    await database`UPDATE model.platform_models SET inference = ${gateway}::jsonb`;
    expect((await apply(model({ prices: [price({ input: "0.2" })] }))).applied).toBeTrue();
    expect(await connection()).toEqual(gateway);
    await database`UPDATE model.platform_models SET inference = NULL`;
    expect((await apply(model({ prices: [price({ input: "0.2" })] }))).applied).toBeTrue();
    expect(await connection()).toEqual(model().inference);
  });

  test("decision prices survive a price change and the removal of their model from the list", async () => {
    await apply(model(), model({ model_name: "dropped" }));
    await addDecisionPrices();
    const decisions = () => database`SELECT p.*, m.model_name, m.decision_revision_id AS current FROM model.platform_model_prices AS p
      JOIN model.platform_models AS m ON m.id = p.platform_model_id WHERE p.decision_revision_id IS NOT NULL ORDER BY p.id`.then((rows) => [...rows]);
    const before = await decisions();
    expect(before).toHaveLength(2);
    expect((await apply(model({ prices: [price({ input: "0.2" })] }))).applied).toBeTrue();
    expect(await decisions()).toEqual(before);
    expect((await chatPrices()).map(({ input }) => input)).toEqual(["200000000"]);
    expect([...await database`SELECT model_name, inference IS NULL AS unlisted FROM model.platform_models ORDER BY model_name`])
      .toEqual([{ model_name: MODEL_NAME, unlisted: false }, { model_name: "dropped", unlisted: true }]);
    expect(await seedModels(database, desiredRows([model({ prices: [price({ input: "0.2" })] })]), true)).toEqual(NOTHING);
  });

  test("a last write that fails leaves nothing behind, and the next apply succeeds", async () => {
    await apply(model({ model_name: "dropped" }));
    const before = await stored();
    await database`CREATE FUNCTION model.refuse_test_write() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'refused'; END $$`;
    await database`CREATE TRIGGER refuse_test_write BEFORE UPDATE ON model.revision FOR EACH ROW EXECUTE FUNCTION model.refuse_test_write()`;
    try {
      await expect(apply(model())).rejects.toMatchObject({ errno: "P0001", message: "refused" });
    } finally {
      await database`DROP FUNCTION model.refuse_test_write() CASCADE`;
    }
    expect(await stored()).toEqual(before);
    expect((await apply(model())).applied).toBeTrue();
  });

  test("one hundred applies at once write once", async () => {
    const before = await revision();
    const clients = Array.from({ length: CONNECTIONS }, openDatabase);
    try {
      const results = await Promise.all(Array.from({ length: CALLERS }, (_, caller) =>
        seedModels(clients[caller % CONNECTIONS] ?? database, desiredRows([model()]), true)));
      expect(results.filter(({ applied }) => applied)).toHaveLength(1);
    } finally {
      await Promise.all(clients.map((client) => client.close()));
    }
    expect(await revision()).toBe(before + 1n);
    expect(await chatPrices()).toHaveLength(1);
  });
});

/** Gives every stored model a decision revision with one price of its own. */
async function addDecisionPrices(): Promise<void> {
  await database`INSERT INTO model.decision_revisions (id, platform_model_id, revision, definition, created_at)
    SELECT uuidv7(), id, 'reviewed', '{}', now() FROM model.platform_models`;
  await database`UPDATE model.platform_models AS m SET decision_revision_id = r.id FROM model.decision_revisions AS r WHERE r.platform_model_id = m.id`;
  await database`INSERT INTO model.platform_model_prices (id, platform_model_id, decision_revision_id, effective_from, prompt_tokens_above,
      input_nanos_per_mtok, cached_input_nanos_per_mtok, output_nanos_per_mtok, source_url, verified_at, conditions, created_at, updated_at)
    SELECT uuidv7(), id, decision_revision_id, ${START}, 0, 900, 90, 4500, '', now(), '', now(), now() FROM model.platform_models`;
}
