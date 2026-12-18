import { z } from "zod";

export type Request = <T>(method: string, path: string, body?: unknown) => Promise<T>;
/** Runs the 1Password command line with these arguments and returns its output. */
export type Op = (args: string[]) => Promise<string>;
type Bag = Record<string, string>;

const SecretNames = z.object({secrets: z.array(z.object({name: z.string()}))});

export class LocalBootstrapError extends Error {
  constructor(message: string, readonly status?: number) { super(message); }
}

export async function runOp(args: string[]): Promise<string> {
  const child = Bun.spawn(["op", ...args], {stdin: "ignore", stdout: "pipe", stderr: "inherit", signal: AbortSignal.timeout(20_000)});
  const output = await new Response(child.stdout).text();
  if (await child.exited !== 0) throw new LocalBootstrapError(`1Password could not run: op ${args[0]} ${args[1] ?? ""}`.trim());
  return output;
}

export type SecretKind = "custom_secret" | "provider_key" | "custom_endpoint" | "platform_key" | "webhook_secret";

/** An existing encrypted bag survives repeat setup with or without machine credentials. */
export async function saveSecret(
  request: Request,
  workspaceId: string,
  name: string,
  kind: SecretKind,
  data: Bag | (() => Bag | Promise<Bag>),
): Promise<void> {
  const path = `/v1/workspaces/${workspaceId}/secrets`;
  const {secrets} = SecretNames.parse(await request<unknown>("GET", path));
  if (!secrets.some(row => row.name === name)) {
    await request("POST", path, {name, kind, data: typeof data === "function" ? await data() : data});
  }
}

/** Only the dedicated system workspace owns the paid search vendor keys. */
export async function configureWebVendors(request: Request, workspaceId: string, op: Op, configuredWorkspace?: string): Promise<void> {
  if (configuredWorkspace && configuredWorkspace !== workspaceId) return;
  const vault = process.env.ACCEPTANCE_LOCAL_CONNECTOR_VAULT;
  for (const vendor of ["parallel", "exa"]) {
    const variable = `${vendor.toUpperCase()}_API_KEY`;
    const supplied = process.env[variable];
    if (vendor === "exa" && !supplied && !vault) continue;
    await saveSecret(request, workspaceId, `search-${vendor}`, "platform_key", async () => {
      const key = supplied || (vault && await op(["read", "--no-newline", `op://${vault}/${vendor}/credential`]));
      if (!key) throw new LocalBootstrapError(`supply ${variable} or a development vault credential for initial web search setup`);
      return {api_key: key};
    });
  }
}
