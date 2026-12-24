import { afterAll, beforeEach, describe, expect, test } from "bun:test";
import { SQL } from "bun";
import { type App, AppRefused, parseApps, readApps } from "./apps";
import { seedApps } from "./seed";

const DATABASE_URL = Bun.env.TEST_CATALOGUE_DATABASE_URL;
const NOTHING = { added: [], changed: [], applied: false };
const TENANT = "0199a801-1000-7000-8000-000000000027";
const WORKSPACE = "0199a801-1000-7000-8000-000000000028";
const database = new SQL(DATABASE_URL ?? "postgres://unset");
const apps = await readApps();

/** The list with the Notion entry changed. */
function withNotion(change: object): App[] {
  return parseApps(apps.map((app) => app.id === "notion-mcp" ? { ...app, ...change } : app));
}

/** Every stored row by its id, with whether a later write touched it. */
async function published(): Promise<unknown> {
  const rows = await database`SELECT provider, manifest, updated_at = created_at AS untouched FROM connector.apps`;
  return Object.fromEntries(rows.map(({ provider, ...row }: { provider: string }) => [provider, row]));
}

/** What `published` answers once `list` is stored and only `touched` was updated. */
function stored(list: App[], touched?: string): unknown {
  return Object.fromEntries(list.map(({ id, ...manifest }) => [id, { manifest, untouched: id !== touched }]));
}

/** Gives a workspace a secret named after an app. */
async function saveSecret(kind: string): Promise<void> {
  await database`INSERT INTO identity.tenants (id, name, created_at) VALUES (${TENANT}, 'Apps', now())`;
  await database`INSERT INTO identity.workspaces (id, tenant_id, name, created_at) VALUES (${WORKSPACE}, ${TENANT}, 'Apps', now())`;
  await database`INSERT INTO vault.secrets (id, workspace_id, key_name, kek_version, dek_ciphertext, dek_nonce, dek_tag,
      secret_nonce, secret_ciphertext, secret_tag, meta_kind, created_at, updated_at)
    VALUES (${Bun.randomUUIDv7()}, ${WORKSPACE}, 'notion-mcp', 1, '', '', '', '', '', '', ${kind}, now(), now())`;
}

describe.skipIf(!DATABASE_URL)("app publisher", () => {
  beforeEach(async () => {
    await database`DELETE FROM connector.apps`;
    await database`DELETE FROM identity.tenants WHERE id = ${TENANT}`;
  });
  afterAll(() => database.close());

  test("a diff writes nothing, an apply writes every app, and a second apply has nothing to do", async () => {
    const added = apps.map((app) => app.id);
    expect(await seedApps(database, apps)).toEqual({ added, changed: [], applied: false });
    expect(await published()).toEqual({});
    expect(await seedApps(database, apps, true)).toEqual({ added, changed: [], applied: true });
    expect(await published()).toEqual(stored(apps));
    expect(await seedApps(database, apps, true)).toEqual(NOTHING);
  });

  test("any change but the resource is published, and touches that app alone", async () => {
    await seedApps(database, withNotion({ name: "Amber Otter", token_url: "https://mcp.notion.com/token", scopes: [], retired: false }), true);
    // Aged, so an update in the same millisecond still shows.
    await database`UPDATE connector.apps SET created_at = created_at - interval '1 hour', updated_at = updated_at - interval '1 hour'`;
    const list = withNotion({ name: "Notion pages", token_url: "https://api.notion.com/token", scopes: ["read"], retired: true });
    expect(await seedApps(database, list, true))
      .toEqual({ added: [], changed: ["notion-mcp: name, retired, token_url, scopes"], applied: true });
    expect(await published()).toEqual(stored(list, "notion-mcp"));
  });

  test("the command prints the difference, and writes it only with --apply", async () => {
    await seedApps(database, withNotion({ description: "Old words" }).filter((app) => app.id !== "zoho"), true);
    const command = (...options: string[]) => Bun.spawnSync([process.execPath, `${import.meta.dir}/seed.ts`, ...options],
      { env: { DATABASE_URL } }).stdout.toString();
    const difference = "  + zoho\n  ~ notion-mcp: description\n1 added; 1 changed\n";
    expect(command()).toBe(`${difference}✓ nothing written\n`);
    expect(command("--apply")).toBe(`${difference}✓ published\n`);
    expect(command()).toBe("0 added; 0 changed\n✓ nothing written\n");
  });

  test.each([
    ["a published app missing from the list", apps.filter((app) => app.id !== "notion-mcp"),
      "published but missing from the list. Set retired to true instead, so its connections can still be managed"],
    ["another resource under a published id", withNotion({ resource: "https://mcp.notion.com/v2" }),
      "resource cannot change, because every connection is stored with it. Retire this app and add a new id"],
  ])("refuses %s", async (_, list, reason) => {
    await seedApps(database, apps, true);
    await expect(seedApps(database, list, true)).rejects.toThrow(new AppRefused(`notion-mcp: ${reason}`));
    expect(await seedApps(database, apps)).toEqual(NOTHING);
  });

  test("refuses a new app whose id names a workspace's secret, unless that is a sign-in to the app", async () => {
    await saveSecret("custom_secret");
    await expect(seedApps(database, apps, true)).rejects.toThrow(
      new AppRefused("notion-mcp: a workspace already has a secret with this name. Choose another id"));
    expect(await published()).toEqual({});
    await database`UPDATE vault.secrets SET meta_kind = 'connection' WHERE workspace_id = ${WORKSPACE}`;
    expect((await seedApps(database, apps, true)).applied).toBeTrue();
  });
});
