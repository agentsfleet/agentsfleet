import { readdir } from "node:fs/promises";
import { isIP } from "node:net";
import { z } from "zod";
const dir = new URL("../../connectors/", import.meta.url);
const origins = z.record(z.string(), z.array(z.string())).parse(await Bun.file(new URL("origins.json", dir)).json());

const text = z.string().trim().min(1);
const endpoint = z.url().refine(raw => {
  const url = new URL(raw);
  return url.protocol === "https:" && !url.username && !url.password && !url.port
    && Buffer.byteLength(raw) <= 2048 && !/[?#]/.test(raw) && !raw.includes("\\") && url.hostname.includes(".")
    && !isIP(url.hostname) && !url.hostname.startsWith("[") && !url.hostname.endsWith(".")
    && !/\.(localhost|internal|local|localdomain|home\.arpa)$/i.test(url.hostname);
});
export const manifest = z.strictObject({
  schema_version: z.literal(1),
  id: z.string().max(32).regex(/^(?!app-)[a-z][a-z0-9]*(-[a-z0-9]+)*-mcp$/),
  name: text.refine(value => Buffer.byteLength(value) <= 128), description: text, keywords: z.array(text),
  resource: endpoint, authorize_url: endpoint, token_url: endpoint,
  client_auth: z.enum(["client_secret_post", "client_secret_basic", "none"]),
  scopes: z.array(z.string().regex(/^[\x21\x23-\x5b\x5d-\x7e]+$/)), send_resource: z.boolean(),
  token: z.strictObject({
    header: z.string().max(128).regex(/^X-[A-Za-z0-9-]+$/i).nullable(),
    hint: text, read_only: z.boolean(),
  }).nullable(),
  retired: z.boolean(),
});
export type Manifest = z.infer<typeof manifest>;

export function validateSnapshot(input: unknown[], approved: Record<string, string[]> = origins): Manifest[] {
  const rows = z.array(manifest).nonempty().parse(input).sort((a, b) => a.id.localeCompare(b.id));
  const active = rows.filter(row => !row.retired);
  for (const key of ["id", "name", "resource"] as const) {
    const unique = key === "id" ? rows : active;
    if (new Set(unique.map(row => row[key].toLowerCase())).size !== unique.length) throw new Error("Duplicate connector");
  }
  for (const row of rows) {
    for (const url of [row.resource, row.authorize_url, row.token_url])
      if (!approved[row.id]?.includes(new URL(url).origin)) throw new Error("Unapproved origin");
  }
  return rows;
}

export async function readSnapshot() {
  const files = (await readdir(dir)).filter(name => name.endsWith(".json") && name !== "origins.json");
  const rows: unknown[] = [];
  for (const file of files) {
    const value = await Bun.file(new URL(file, dir)).json();
    if (file !== value.id + ".json") throw new Error("Connector filename mismatch");
    rows.push(value);
  }
  if (Object.keys(origins).length !== rows.length) throw new Error("Incomplete connector checkout");
  return validateSnapshot(rows);
}
