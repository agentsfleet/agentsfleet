import { afterAll, beforeEach, describe, expect, test } from "bun:test";
import { desiredRows } from "./catalogue";
import { seedModels } from "./seed";
import { DATABASE_URL, deleteModels, model, MODEL_NAME, openDatabase, price } from "./test-fixtures";

const database = openDatabase();
const DAEMON = `${import.meta.dir}/../../../rustd/crates/daemon`;
const FIRST_PAGE = `${DAEMON}/afd_tenant/src/sql/models/select_library_page_first.sql`;
const NEXT_PAGE = `${DAEMON}/afd_tenant/src/sql/models/select_library_page_after.sql`;
const REGISTRY_RATES = `${DAEMON}/afd_credential/src/provider/entries/sql/select_rates_for_pairs.sql`;
const PROVIDER = "fireworks";
const SECOND_MODEL = "second-model";
const LONG_AGO = "2000-01-01T00:00:00Z";
const MODELS = [
  model({ prices: [price({ effective_from: LONG_AGO }), price({ effective_from: LONG_AGO, prompt_tokens_above: 272_000, input: "4" })] }),
  model({ model_name: SECOND_MODEL, prices: [price({ effective_from: LONG_AGO })] }),
  model({ model_name: "ended", prices: [price({ effective_from: LONG_AGO, effective_until: "2001-01-01T00:00:00Z" })] }),
  model({ model_name: "not-started", prices: [price({ effective_from: "2100-01-01T00:00:00Z" })] }),
];

describe.skipIf(!DATABASE_URL)("the prices the daemon quotes from what was published", () => {
  beforeEach(async () => {
    await deleteModels(database);
    await seedModels(database, desiredRows(MODELS), true);
  });
  afterAll(() => database.close());

  test("the registry quotes one current base price for each exact provider and model", async () => {
    const rows = await database.file(REGISTRY_RATES, [database.array([PROVIDER, PROVIDER, PROVIDER, PROVIDER, "openai"], "TEXT"),
      database.array([MODEL_NAME, SECOND_MODEL, "ended", "not-started", MODEL_NAME], "TEXT")]);
    const quoted = rows.map((row: { model_name: string; input_nanos_per_mtok: string }) => [row.model_name, row.input_nanos_per_mtok]);
    expect(quoted.toSorted()).toEqual([[MODEL_NAME, "150000000"], [SECOND_MODEL, "150000000"]]);
  });

  test("the model list leaves out ended and future prices, and its next page repeats no model", async () => {
    const [first, ...others] = await database.file(FIRST_PAGE, [PROVIDER, 1, false]);
    expect([first.model_name, others]).toEqual([MODEL_NAME, []]);
    const next = await database.file(NEXT_PAGE, [PROVIDER, first.display_key, first.vendor_key, first.id, 10, false]);
    expect(next.map((row: { model_name: string }) => row.model_name)).toEqual([SECOND_MODEL]);
    expect(await database.file(FIRST_PAGE, ["openai", 10, false])).toHaveLength(0);
  });

  test("a new rate moves the model list's date and keeps the model's identifier", async () => {
    // Aged, so a write in the same millisecond still shows.
    await database`UPDATE model.platform_models SET updated_at = updated_at - interval '1 hour'`;
    await database`UPDATE model.platform_model_prices SET updated_at = updated_at - interval '1 hour'`;
    const [before] = await database.file(FIRST_PAGE, [PROVIDER, 1, false]);
    await seedModels(database, desiredRows([model({ prices: [price({ effective_from: LONG_AGO, input: "0.0375" })] }), ...MODELS.slice(1)]), true);
    const [after] = await database.file(FIRST_PAGE, [PROVIDER, 1, false]);
    expect([after.id, after.input_nanos_per_mtok]).toEqual([before.id, "37500000"]);
    expect(after.updated_at.getTime()).toBeGreaterThan(before.updated_at.getTime());
  });
});
