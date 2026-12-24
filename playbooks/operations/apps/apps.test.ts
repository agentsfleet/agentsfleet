import { expect, test } from "bun:test";
import { AppRefused, parseApps, readApps } from "./apps";

const apps = await readApps();

/** An entry of the list with `change` written over it. */
function entry(id: string, change: object = {}): object {
  return { ...apps.find((app) => app.id === id), ...change };
}

// No test here depends on what a real MCP app's entry says, so adding, changing or retiring one edits apps.json alone.
test("lists every app the daemon has its own code for", () => {
  expect(apps.map((app) => app.id).filter((id) => !id.endsWith("-mcp")).sort())
    .toEqual(["github", "jira", "linear", "pushover", "slack", "zoho"]);
});

test.each([
  ["notion-mcp", "name", " "], ["notion-mcp", "description", undefined], ["notion-mcp", "keywords", "docs"],
  ["notion-mcp", "resource", "http://mcp.notion.com/mcp"], ["notion-mcp", "authorize_url", "https://localhost/authorize"],
  ["notion-mcp", "token_url", "https://127.0.0.1/token"], ["notion-mcp", "client_auth", "private_key_jwt"],
  ["notion-mcp", "scopes", ["read write"]], ["notion-mcp", "send_resource", "yes"], ["notion-mcp", "retired", null],
  ["notion-mcp", "token", { header: "X Key", hint: "A key", read_only: true }],
  ["slack", "token_url", undefined], ["slack", "scope_separator", ";"], ["slack", "authorize_params", { prompt: true }],
  ["pushover", "subscribe_url", "not an address"], ["pushover", "validate_url", undefined],
])("refuses %s with %s set to %j", (id, field, value) => {
  expect(() => parseApps([entry(id, { [field]: value })])).toThrow(new RegExp(`^${id}\n✖ .*\n {2}→ at ${field}`));
});

test.each(["datadog", "app-notion-mcp", "Notion-mcp", `${"a".repeat(29)}-mcp`])("refuses the id %s", (id) => {
  expect(() => parseApps([entry("notion-mcp", { id })])).toThrow(new RegExp(`^${id}\n✖ .*\n {2}→ at id`));
});

test.each(["notion-mcp", "slack", "pushover"])("refuses a field %s does not have, such as a client secret", (id) => {
  expect(() => parseApps([entry(id, { client_secret: "never" })])).toThrow(new AppRefused(`${id}\n✖ Unrecognized key: "client_secret"`));
});

test("refuses one id twice, and one name on two active apps", () => {
  const active = { name: "Notion", retired: false };
  const twin = entry("notion-mcp", { ...active, id: "notion-two-mcp" });
  expect(() => parseApps([entry("notion-mcp"), entry("notion-mcp")])).toThrow(new AppRefused("notion-mcp: two apps share an id"));
  expect(() => parseApps([entry("notion-mcp", active), twin])).toThrow(new AppRefused("Notion: two active apps share a name"));
  expect(parseApps([entry("notion-mcp", { ...active, retired: true }), twin])).toHaveLength(2);
});

test("the command fails on a refused connection and prints no password", () => {
  const { exitCode, stdout, stderr } = Bun.spawnSync([process.execPath, `${import.meta.dir}/seed.ts`],
    { env: { DATABASE_URL: "postgres://user:sentinel@127.0.0.1:1/apps" } });
  expect({ exitCode, stdout: stdout.toString() }).toEqual({ exitCode: 1, stdout: "" });
  expect(stderr.toString()).toMatch(/^✗ apps not published: database error \(ERR_POSTGRES_\w+\); no credentials logged\n$/);
});
