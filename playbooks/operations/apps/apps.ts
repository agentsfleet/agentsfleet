import { z } from "zod";

const APPS = new URL("apps.json", import.meta.url);
const text = z.string().trim().min(1);
// Tokens and client secrets are sent to these addresses.
const address = z.url({ protocol: /^https$/, hostname: z.regexes.domain, error: "must be an https address" });
const shown = { name: text, description: text, keywords: z.array(text), retired: z.boolean() };
const signIn = { authorize_url: address, token_url: address, scopes: z.array(z.string().regex(/^\S+$/)) };

/** An app reached over its vendor's MCP server. Another one needs only an entry in apps.json. */
const mcpApp = z.strictObject({
  // The daemon takes 32 characters for a server's name. `app-<id>` names our client credentials.
  id: z.string().max(32).regex(/^(?!app-)[a-z][a-z0-9]*(-[a-z0-9]+)*-mcp$/), ...shown, ...signIn,
  resource: address, client_auth: z.enum(["client_secret_post", "client_secret_basic", "none"]), send_resource: z.boolean(),
  token: z.strictObject({ header: z.string().regex(/^[\w-]+$/).nullable(), hint: text, read_only: z.boolean() }).nullable(),
});
/** An app with its own code in the daemon. */
const nativeApp = z.discriminatedUnion("id", [
  z.strictObject({ id: z.enum(["github", "jira", "linear", "slack", "zoho"]), ...shown, ...signIn,
    scope_separator: z.enum([",", " "]), authorize_params: z.record(z.string(), z.string()) }),
  z.strictObject({ id: z.literal("pushover"), ...shown, subscribe_url: address, validate_url: address }),
], "an id ends in -mcp, unless the daemon has its own code for the app");
export type App = z.infer<typeof mcpApp> | z.infer<typeof nativeApp>;

export class AppRefused extends Error {}

export function refuse(apps: string[], reason: string): void {
  if (apps.length > 0) throw new AppRefused(`${apps.join(", ")}: ${reason}`);
}

export function parseApps(list: unknown): App[] {
  const apps = z.array(z.looseObject({ id: z.string() })).parse(list).map((entry) => {
    const app = (entry.id.endsWith("-mcp") ? mcpApp : nativeApp).safeParse(entry);
    if (!app.success) throw new AppRefused(`${entry.id}\n${z.prettifyError(app.error)}`);
    return app.data;
  });
  refuse(repeated(apps.map((app) => app.id)), "two apps share an id");
  refuse(repeated(apps.filter((app) => !app.retired).map((app) => app.name)), "two active apps share a name");
  return apps;
}

export async function readApps(): Promise<App[]> {
  return parseApps(await Bun.file(APPS).json());
}

function repeated(values: string[]): string[] {
  return values.filter((value, index) => values.indexOf(value) !== index);
}
