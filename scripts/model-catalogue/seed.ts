import type { Catalogue } from "./catalogue";
import type { SQL } from "bun";
import { z } from "zod";
import { seed, type QueryClient, type SeedResult } from "../catalogue/database";
import { catalogueDiff, desiredRows, modelRowsSchema, type ModelRow } from "./rows";
import { BUMP_VERSION, DELETE_MODELS, DELETE_PRICES, LOCK_VERSION, SELECT_ROWS, UPSERT_MODELS, UPSERT_PRICES } from "./statements";

export { openCatalogueDatabase, seedReport, type SeedResult } from "../catalogue/database";

const version = z.tuple([z.object({ number: z.string().regex(/^\d+$/) })]);

export function seedCatalogue(database: SQL, catalogue: Catalogue, apply = false): Promise<SeedResult> {
  const wanted = desiredRows(catalogue);
  return seed(database, apply, async tx => version.parse(await tx.unsafe(LOCK_VERSION)), async tx => ({
    diff: catalogueDiff(wanted, modelRowsSchema.parse(await tx.unsafe(SELECT_ROWS))),
    write: () => writeRows(tx, wanted),
  }));
}

async function writeRows(database: QueryClient, wanted: ModelRow[]): Promise<void> {
  const identities = wanted.map(({ prices: _, ...identity }) => ({ id: Bun.randomUUIDv7(), ...identity }));
  const prices = wanted.flatMap((model) => model.prices.map((price) => ({
    id: Bun.randomUUIDv7(), provider: model.provider, model_name: model.model_name, ...price,
  })));
  await database.unsafe(UPSERT_MODELS, [identities]);
  await database.unsafe(UPSERT_PRICES, [prices]);
  await database.unsafe(DELETE_PRICES, [prices]);
  await database.unsafe(DELETE_MODELS, [identities]);
  await database.unsafe(BUMP_VERSION);
}
