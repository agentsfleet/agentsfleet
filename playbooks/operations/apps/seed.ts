import { SQL } from "bun";
import { z } from "zod";
import { type App, AppRefused, readApps, refuse } from "./apps";

type SeedResult = { added: string[]; changed: string[]; applied: boolean };

const [READ, COLLISIONS, PUBLISH] = await Promise.all(["read", "collisions", "publish"]
  .map((name) => Bun.file(`${import.meta.dir}/sql/${name}.sql`).text()));
const publishedSchema = z.array(z.object({ app: z.looseObject({ id: z.string() }) }));
const collisionsSchema = z.array(z.object({ key_name: z.string() }));
const argumentsSchema = z.array(z.literal("--apply")).max(1);
const databaseUrlSchema = z.url({ protocol: /^postgres(ql)?$/, error: "DATABASE_URL must be a Postgres address" });

/** Compares the list with the published apps and, with `apply`, writes the difference. */
export async function seedApps(database: SQL, apps: App[], apply = false): Promise<SeedResult> {
  return database.begin(async (transaction) => {
    const rows = publishedSchema.parse(await transaction.unsafe(READ));
    const published = new Map(rows.map(({ app }) => [app.id, app]));
    const listed = new Set(apps.map((app) => app.id));
    const added = [...listed].filter((id) => !published.has(id));
    const changed = apps.map((app) => ({ id: app.id, fields: changedFields(app, published.get(app.id)) }))
      .filter(({ fields }) => fields.length > 0);
    refuse([...published.keys()].filter((id) => !listed.has(id)),
      "published but missing from the list. Set retired to true instead, so its connections can still be managed");
    refuse(changed.filter(({ fields }) => fields.includes("resource")).map(({ id }) => id),
      "resource cannot change, because every connection is stored with it. Retire this app and add a new id");
    refuse(collisionsSchema.parse(await transaction.unsafe(COLLISIONS, [added])).map((row) => row.key_name),
      "a workspace already has a secret with this name. Choose another id");
    const applied = apply && added.length + changed.length > 0;
    if (applied) await transaction.unsafe(PUBLISH, [apps]);
    return { added, changed: changed.map(({ id, fields }) => `${id}: ${fields.join(", ")}`), applied };
  });
}

function changedFields(app: Record<string, unknown>, published = app): string[] {
  return Object.keys({ ...app, ...published }).filter((field) => !Bun.deepEquals(app[field], published[field]));
}

async function run(): Promise<void> {
  const apply = argumentsSchema.parse(Bun.argv.slice(2)).length > 0;
  const apps = await readApps();
  const database = new SQL(databaseUrlSchema.parse(Bun.env.DATABASE_URL), { max: 1, connectionTimeout: 5 });
  try {
    const { added, changed, applied } = await seedApps(database, apps, apply);
    for (const app of added) console.log(`  + ${app}`);
    for (const app of changed) console.log(`  ~ ${app}`);
    console.log(`${added.length} added; ${changed.length} changed`);
    console.log(applied ? "✓ published" : "✓ nothing written");
  } finally {
    await database.close();
  }
}

/** A database error can repeat the connection string, so only messages known to be safe are printed. */
function reason(error: unknown): string {
  if (error instanceof z.ZodError) return z.prettifyError(error);
  if (error instanceof AppRefused || error instanceof SyntaxError) return error.message;
  const code = error instanceof SQL.PostgresError ? error.errno ?? error.code : "unexpected";
  return `database error (${code}); no credentials logged`;
}

if (import.meta.main) {
  await run().catch((error: unknown) => {
    console.error(`✗ apps not published: ${reason(error)}`);
    process.exitCode = 1;
  });
}
