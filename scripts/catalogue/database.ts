import { SQL } from "bun";
import { z } from "zod";
import { hasChanges, type CatalogueDiff } from "./diff";
export type SeedResult = { diff: CatalogueDiff; applied: boolean };
const TIMEOUT_SECONDS = 5;
const POOL_SIZE = 1;
const postgres = z.url({ protocol: /^postgres(ql)?$/ }).max(8192);
export type QueryClient = Pick<SQL, "unsafe">;
export const statements = (dir: string) => (name: string) => Bun.file(`${dir}/sql/${name}.sql`).text();

export function openCatalogueDatabase(url: string): SQL {
  return new SQL(postgres.parse(url), { max: POOL_SIZE, connectionTimeout: TIMEOUT_SECONDS, idleTimeout: TIMEOUT_SECONDS });
}

export function seedReport(result: SeedResult): string[] {
  const { diff } = result;
  const lines = [
    ...diff.added.map((key) => `  + ${key}`),
    ...diff.changed.map((key) => `  ~ ${key}`),
    ...diff.deleted.map((key) => `  - ${key}`),
    `${diff.added.length} added; ${diff.changed.length} changed; ${diff.deleted.length} deleted`,
  ];
  return [...lines, result.applied ? "✓ catalogue and generation committed" : "✓ diff only; no rows written"];
}


/** Only the selected adapter knows how to lock, read and publish its rows. */
export async function seed<T extends {diff: CatalogueDiff}>(
  db: SQL, apply: boolean, lock: (tx: QueryClient) => Promise<unknown>,
  plan: (tx: QueryClient) => Promise<T & {write: () => Promise<void>}>,
) {
  return db.begin(async tx => {
    if (apply) await lock(tx);
    const {write, ...result} = await plan(tx);
    const applied = apply && hasChanges(result.diff);
    if (applied) await write();
    return {...result, applied};
  });
}

export async function runCatalogue<T extends SeedResult>(
  url: string, run: (db: SQL) => Promise<T>, output: (line: string) => void = console.log,
) {
  const db = openCatalogueDatabase(url);
  try {
    const result = await run(db);
    seedReport(result).forEach(line => output(line));
    return result;
  } finally { await db.close(); }
}
