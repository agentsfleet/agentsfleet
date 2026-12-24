import { SQL } from "bun";
import { z } from "zod";
import { type Change, compare, desiredRows, identity, liveRowsSchema, type Model, type ModelRow, readModels } from "./catalogue";

type SeedResult = { changes: Change[]; applied: boolean };

const [READ, UPSERT_MODELS, UPSERT_PRICES, PRUNE] = await Promise.all(["read", "upsert_models", "upsert_prices", "prune"]
  .map((name) => Bun.file(`${import.meta.dir}/sql/${name}.sql`).text()));
const argumentsSchema = z.array(z.literal("--apply")).max(1);
const databaseUrlSchema = z.url({ protocol: /^postgres(ql)?$/, error: "DATABASE_URL must be a Postgres address" });

/** Compares the list with the database and, with `apply`, writes the difference in the same transaction. */
export async function seedModels(database: SQL, wanted: ModelRow[], apply = false): Promise<SeedResult> {
  return database.begin(async (transaction) => {
    // Held until the commit, so another apply or an administrator's edit waits and then sees these prices.
    if (apply) await transaction`SELECT number FROM model.revision WHERE id = 1 FOR UPDATE`;
    const changes = compare(wanted, liveRowsSchema.parse(await transaction.unsafe(READ)));
    const applied = apply && changes.length > 0;
    if (applied) {
      const changed = new Set(changes.map(({ model }) => model));
      const rows = wanted.filter((row) => changed.has(identity(row))).map((row) => ({
        ...row, id: Bun.randomUUIDv7(), prices: row.prices.map((price) => ({ ...price, id: Bun.randomUUIDv7() })),
      }));
      await transaction.unsafe(UPSERT_MODELS, [rows]);
      await transaction.unsafe(UPSERT_PRICES, [rows]);
      await transaction.unsafe(PRUNE, [wanted]);
      // A daemon keeps the prices it has read until this number moves.
      await transaction`UPDATE model.revision SET number = number + 1, updated_at = now() WHERE id = 1`;
    }
    return { changes, applied };
  });
}

/** What the operator reads before a write: each price that moves, and each model that is left out. */
export function report(models: Model[], { changes, applied }: SeedResult): string[] {
  const count = (mark: Change["mark"]) => changes.filter((change) => change.mark === mark).length;
  return [
    ...models.filter(({ context }) => context === null).map((model) => `NOT SEEDED ${identity(model)}: ${model.context_unverified_reason}`),
    ...changes.length > 0 ? ["Each price is old → new, in dollars per million tokens."] : [],
    ...changes.flatMap(({ mark, model, prices }) =>
      [`  ${mark} ${model}${prices.length > 0 ? "" : ": prices unchanged"}`, ...prices.map((price) => `      ${price}`)]),
    `${count("+")} added; ${count("~")} changed; ${count("-")} deleted`,
    applied ? "✓ published" : "✓ nothing written",
  ];
}

async function run(): Promise<void> {
  const apply = argumentsSchema.parse(Bun.argv.slice(2)).length > 0;
  const models = await readModels();
  const database = new SQL(databaseUrlSchema.parse(Bun.env.DATABASE_URL), { max: 1, connectionTimeout: 5 });
  try {
    for (const line of report(models, await seedModels(database, desiredRows(models), apply))) console.log(line);
  } finally {
    await database.close();
  }
}

/** A database error can repeat the connection string, so only messages known to be safe are printed. */
function reason(error: unknown): string {
  if (error instanceof z.ZodError) return z.prettifyError(error);
  if (error instanceof SyntaxError) return error.message;
  const code = error instanceof SQL.PostgresError ? error.errno ?? error.code : "unexpected";
  return `database error (${code}); no credentials logged`;
}

if (import.meta.main) {
  await run().catch((error: unknown) => {
    console.error(`✗ models not published: ${reason(error)}`);
    process.exitCode = 1;
  });
}
