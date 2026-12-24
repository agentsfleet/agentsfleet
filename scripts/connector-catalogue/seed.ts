import type { SQL } from "bun";
import { z } from "zod";
import { seed, statements } from "../catalogue/database";
import { diffRows } from "../catalogue/diff";
import { manifest, type Manifest } from "./manifest";

const [read, publish, lock, collisions] = await Promise.all(["read", "publish", "lock", "collisions"].map(statements(import.meta.dir)));

function binding(row: Manifest) {
  const { resource, authorize_url, token_url, client_auth, scopes, send_resource } = row;
  return { resource, authorize_url, token_url, client_auth, scopes, send_resource };
}

export async function seedConnectors(db: SQL, wanted: Manifest[], approval?: string) {
  return seed(db, Boolean(approval), tx => tx.unsafe(lock), async tx => {
    const rows = z.array(z.object({ manifest, generation: z.string() })).parse(await tx.unsafe(read));
    const live = rows.map(row => row.manifest);
    const diff = diffRows(wanted, live, row => row.id, (next, previous) => {
      if (!Bun.deepEquals(binding(previous), binding(next)))
        throw new Error("An authorization change needs a new id and consent");
      return Bun.deepEquals(next, previous);
    });
    if (diff.deleted.length) throw new Error("Missing definitions. Retire explicitly.");
    const generation = rows.reduce((n, row) => BigInt(row.generation) > n ? BigInt(row.generation) : n, 0n);
    const digest = new Bun.CryptoHasher("sha256").update(JSON.stringify({ rows, wanted })).digest("hex");
    if (approval && approval !== digest) throw new Error("Stale approval");
    if (diff.added.length && (await tx.unsafe(collisions, [diff.added]))[0].collision)
      throw new Error("A workspace secret already uses the provider id");
    return {diff, digest, async write() {
      const changed = new Set([...diff.added, ...diff.changed]);
      await tx.unsafe(publish, [wanted.filter(row => changed.has(row.id)), String(generation + 1n)]);
    }};
  });
}
