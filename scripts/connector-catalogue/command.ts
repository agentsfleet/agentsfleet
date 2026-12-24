import { z } from "zod";
import { openCatalogueDatabase, runCatalogue } from "../catalogue/database";
import { hasChanges } from "../catalogue/diff";
import { readSnapshot } from "./manifest";
import { seedConnectors } from "./seed";

async function run() {
  const [action, ...args] = Bun.argv.slice(2);
  const rows = await readSnapshot();
  if (args.length) throw new Error();
  if (action === "check") {
    // The old database may not have a connector catalogue yet.
    const db = openCatalogueDatabase(z.string().parse(Bun.env.DATABASE_URL));
    try {
      await db`SELECT 1`;
      console.log("Migrator connection verified");
    } finally { await db.close(); }
    return;
  }
  if (action === "bags") {
    for (const row of rows) if (!row.retired) console.log("app-" + row.id, row.client_auth);
    return;
  }
  if (!["diff", "apply", "verify"].includes(action)) throw new Error();
  const approval = action === "apply" ? z.string().regex(/^[a-f0-9]{64}$/).parse(Bun.env.CONNECTOR_APPROVAL) : undefined;
  const result = await runCatalogue(z.string().parse(Bun.env.DATABASE_URL), db => seedConnectors(db, rows, approval));
  if (action === "verify" && hasChanges(result.diff)) process.exitCode = 1;
  if (action === "diff") console.log("CONNECTOR_APPROVAL=" + result.digest);

}

if (import.meta.main) await run().catch(() => {
  console.error(Bun.argv[2] === "check"
    ? "Preflight failed. Check manifests and migrator connectivity before stopping services."
    : "Connector catalogue failed. Check manifests, origins, immutable bindings, database and approval digest.");
  process.exitCode = 1;
});
