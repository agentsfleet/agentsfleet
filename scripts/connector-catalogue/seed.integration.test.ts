import { expect, test } from "bun:test";
import { CATALOGUE_DATABASE_URL, openIntegrationDatabase } from "../catalogue/integration-fixtures";
import type { SQL } from "bun";
import { readSnapshot } from "./manifest";
import { seedConnectors } from "./seed";

async function fixtureWorkspace(db: SQL) {
  const tenant = Bun.randomUUIDv7();
  const workspace = Bun.randomUUIDv7();
  await db`INSERT INTO identity.tenants VALUES (${tenant}, 'Connector tests', now())`;
  await db`INSERT INTO identity.workspaces VALUES (${workspace}, ${tenant}, 'Connector tests', now())`;
  return {tenant, workspace};
}

// Publication and the workspace writer take opposite modes of the same lock.
function writeCustomSecret(db: Pick<SQL, "unsafe">, workspace: string, name: string) {
  return db.unsafe(`
    INSERT INTO vault.secrets (id, workspace_id, key_name, kek_version, dek_ciphertext, dek_nonce,
      dek_tag, secret_nonce, secret_ciphertext, secret_tag, meta_kind, created_at, updated_at)
    VALUES ($1, $2, $3, 1, ''::bytea, ''::bytea, ''::bytea, ''::bytea, ''::bytea, ''::bytea,
      'custom_secret', now(), now())`, [Bun.randomUUIDv7(), workspace, name]);
}

// The same migrated, disposable database as the model seeder suite.
test.skipIf(!CATALOGUE_DATABASE_URL)("prime, no-op, concurrent update, rollback, retirement and missing files", async () => {
  const db = openIntegrationDatabase();
  const other = openIntegrationDatabase();
  const publisher = openIntegrationDatabase();
  try {
    const rows = await readSnapshot();
    const {tenant, workspace} = await fixtureWorkspace(db);
    const [candidate] = rows;
    if (!candidate) throw new Error("Missing connector profile");
    const lock = "SELECT pg_try_advisory_xact_lock('connector.catalogue'::regclass::oid::bigint) AS locked";
    await db.begin(async tx => {
      await writeCustomSecret(tx, workspace, candidate.id);
      expect((await other.unsafe(lock))[0].locked).toBeFalse();
    });
    await expect(seedConnectors(db, rows)).rejects.toThrow("workspace secret already uses");
    await db`DELETE FROM vault.secrets WHERE workspace_id = ${workspace}`;

    const first = await seedConnectors(db, rows);
    expect(first.applied).toBeFalse();
    expect(first.diff.added).toHaveLength(8);
    expect((await seedConnectors(db, rows, first.digest)).applied).toBeTrue();
    await expect(writeCustomSecret(other, workspace, candidate.id)).rejects.toMatchObject({
      constraint: "uq_secrets_hosted_provider_name",
    });
    await db`DELETE FROM identity.tenants WHERE id = ${tenant}`;
    const same = await seedConnectors(db, rows);
    expect((await seedConnectors(db, rows, same.digest)).applied).toBeFalse();
    const changed = structuredClone(rows);
    changed[0].description = "New listing";
    const diff = await seedConnectors(db, changed);
    expect(diff.diff.changed).toEqual([changed[0].id]);
    await expect(seedConnectors(db, changed, same.digest)).rejects.toThrow("Stale");
    const start = Promise.withResolvers<void>();
    const racers = Array.from({length: 100}, async (_, index) => {
      await start.promise;
      return seedConnectors(index % 2 ? other : publisher, changed, diff.digest);
    });
    const settled = Promise.allSettled(racers);
    await db.begin(async tx => {
      await tx.unsafe("SELECT pg_advisory_xact_lock('connector.catalogue'::regclass::oid::bigint)");
      start.resolve();
      const cutoff = Date.now() + 1_000;
      for (;;) {
        const [waiting] = await tx.unsafe(`
          SELECT count(*)::int AS n FROM pg_locks
          WHERE locktype = 'advisory' AND NOT granted AND objsubid = 1 AND classid = 0
            AND objid = 'connector.catalogue'::regclass::oid
            AND database = (SELECT oid FROM pg_database WHERE datname = current_database())`);
        if (waiting.n === 2) break;
        if (Date.now() >= cutoff) throw new Error("Both publishers must contend for the lock");
        await Bun.sleep(5);
      }
    });
    const races = await settled;
    expect(races.filter(r => r.status === "fulfilled")).toHaveLength(1);
    for (const race of races) {
      if (race.status === "rejected") expect(race.reason).toEqual(new Error("Stale approval"));
    }
    const rollback = await seedConnectors(db, rows);
    expect((await seedConnectors(db, rows, rollback.digest)).applied).toBeTrue();
    expect((await db.unsafe("SELECT count(*)::int AS n FROM connector.provider_versions"))[0].n).toBe(9);
    await expect(seedConnectors(db, rows.slice(1))).rejects.toThrow("Missing");
    changed[0].resource = "https://new.example.com/mcp";
    await expect(seedConnectors(db, changed)).rejects.toThrow("new id");
    rows[0].retired = true;
    const retiring = await seedConnectors(db, rows);
    expect((await seedConnectors(db, rows, retiring.digest)).applied).toBeTrue();
    expect((await seedConnectors(other, rows)).diff.changed).toEqual([]);
  } finally {
    await Promise.all([db.close(), other.close(), publisher.close()]);
  }
});
